/**
 * Design mode parity, canvas overlays and menus (parity Part 13 and the layer
 * menus of 10.16/10.17). The canvas drawing is not part of this test. The
 * overlays render on their own (the canvas root needs a real 2D context); the
 * canvas menu renders the shared ContextMenu with the same item builder the
 * canvas uses. Layer menus and the status bar render inside the real shell.
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { useCanvasContextMenu } from '../../../canvas/useCanvasContextMenu';
import { SelectionIsolationBreadcrumb } from '../../../canvas/SelectionIsolationBreadcrumb';
import { SelectionPickerPopover } from '../../../canvas/SelectionPickerPopover';
import { TextEditOverlay } from '../../../canvas/TextEditOverlay';
import { ContextMenu } from '../../../shared/ContextMenu';
import { useProjectStore } from '../../../../stores/projectStore';
import { useUiStore } from '../../../../stores/uiStore';
import { useMeasurementStore } from '../../../../stores/measurementStore';
import { makeTextObjectData } from '../../../../test-utils/projectFixtures';
import type { ProjectObject } from '../../../../types/project';
import { APP_COMMANDS } from '../../../../commands/appCommandIds';
import { getEffectiveHotkey } from '../../../../commands/commandRegistry';
import { formatHotkeyLabel } from '../../../../commands/hotkeyLabel';
import { isMacPlatform } from '../../../../utils/platform';
import {
  GROUP_ID,
  RECT_ID,
  TEXT_ID,
  groupSelected,
  imageSelected,
  lineLayer,
  multiSelected,
  rect,
  rectSelected,
  renderDesign,
  renderSurface,
  resetDesignStores,
  textSelected,
  toolLayer,
} from './fixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null), convertFileSrc: (p: string) => p }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ onDragDropEvent: vi.fn(async () => () => {}) }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ onDragDropEvent: vi.fn(async () => () => {}), listen: vi.fn(async () => () => {}) }) }));
vi.mock('../../../canvas/Canvas', () => ({ Canvas: () => <div data-testid="canvas-stub" /> }));

afterEach(() => resetDesignStores());

const item = (id: string) => screen.getByTestId(`context-menu-item-${id}`);
const queryItem = (id: string) => screen.queryByTestId(`context-menu-item-${id}`);

/** The canvas menu exactly as Canvas.tsx mounts it (useCanvasContextMenu + ContextMenu). */
function CanvasMenuHarness() {
  const { menuState, handleContextMenu, closeMenu } = useCanvasContextMenu();
  return (
    <div data-testid="canvas-menu-surface" onContextMenu={handleContextMenu}>
      {menuState.visible && <ContextMenu x={menuState.x} y={menuState.y} items={menuState.items} onClose={closeMenu} />}
    </div>
  );
}

/** Seed a fixture, then right-click the harness surface. */
async function openCanvasMenu(fixture: () => void) {
  await renderSurface(fixture, <CanvasMenuHarness />);
  await act(async () => { fireEvent.contextMenu(screen.getByTestId('canvas-menu-surface'), { clientX: 10, clientY: 10 }); });
}

describe('Design parity: canvas right-click menu (13.5, 13.6)', () => {
  it('13.6 one rectangle: the full item list and its gates', async () => {
    await openCanvasMenu(rectSelected);
    expect(screen.getByTestId('context-menu')).toBeInTheDocument();
    for (const id of ['windows', 'cut', 'copy', 'paste', 'duplicate', 'delete', 'select-all', 'select-similar', 'convert-path', 'convert-bitmap', 'preview', 'show-properties', 'lock']) {
      expect(item(id), id).toBeInTheDocument();
    }
    expect(item('paste-in-place')).toBeDisabled();
    expect(item('group')).toBeDisabled();
    expect(item('ungroup')).toBeDisabled();
    expect(item('convert-path')).toBeEnabled();
    expect(item('cut')).toHaveTextContent('Cut');
    expect(queryItem('unlock')).toBeNull();
    expect(queryItem('extract-nodes-to-path')).toBeNull();
    expect(queryItem('edit-text')).toBeNull();
    expect(screen.getByTestId('context-menu').querySelectorAll('.border-t').length).toBeGreaterThan(0);
  });

  it('Task 4 fix: canvas menu shortcuts read as the menu bar shows them', async () => {
    await openCanvasMenu(rectSelected);
    for (const [id, commandId] of [['cut', APP_COMMANDS.EDIT_CUT], ['group', APP_COMMANDS.ARRANGE_GROUP]] as const) {
      const spec = getEffectiveHotkey(commandId, {});
      expect(spec, id).toBeTruthy();
      const shown = item(id).lastElementChild!.textContent;
      expect(shown, id).toBe(formatHotkeyLabel(spec!, isMacPlatform()));
    }
  });

  it('13.6 nothing selected: Cut, Copy, Duplicate and Delete disabled, Paste and Select All enabled', async () => {
    await openCanvasMenu(lineLayer);
    for (const id of ['cut', 'copy', 'duplicate', 'delete']) expect(item(id), id).toBeDisabled();
    expect(item('paste')).toBeEnabled();
    expect(item('select-all')).toBeEnabled();
    // Task 3: Select Similar honours its disabled state with nothing selected.
    expect(item('select-similar')).toBeDisabled();
  });

  it('13.5 submenus: Windows with Side Panels and panels; Select Similar with six entries', async () => {
    await openCanvasMenu(rectSelected);
    await act(async () => { fireEvent.mouseEnter(item('windows').parentElement!); await new Promise((r) => setTimeout(r, 150)); });
    expect(screen.getByTestId('context-submenu')).toBeInTheDocument();
    expect(item('window-side-panels')).toHaveTextContent('Side Panels');
    await act(async () => { fireEvent.mouseLeave(item('windows').parentElement!); fireEvent.mouseEnter(item('select-similar').parentElement!); await new Promise((r) => setTimeout(r, 150)); });
    for (const id of ['layer', 'type', 'size', 'operation', 'circle_diameter', 'open_closed']) {
      expect(item(`select-similar-${id}`), id).toBeInTheDocument();
    }
  });

  it('13.6 multi-selection: Group enabled', async () => {
    await openCanvasMenu(multiSelected);
    expect(item('group')).toBeEnabled();
  });

  it('13.6 a group: Ungroup enabled', async () => {
    await openCanvasMenu(groupSelected);
    expect(item('ungroup')).toBeEnabled();
  });

  it('13.6 a locked object: Unlock Selected Shapes', async () => {
    await openCanvasMenu(() => {
      rectSelected();
      useProjectStore.setState((s) => ({ project: { ...s.project!, objects: s.project!.objects.map((o) => (o.id === RECT_ID ? { ...o, locked: true } : o)) } }));
    });
    expect(item('unlock')).toHaveTextContent('Unlock Selected Shapes');
    expect(queryItem('lock')).toBeNull();
  });

  it('13.6 a text object: Edit Text', async () => {
    await openCanvasMenu(textSelected);
    expect(item('edit-text')).toHaveTextContent('Edit Text');
  });

  it('13.6 an image: Trace, Adjust, Export Processed Image, Remove Mask', async () => {
    await openCanvasMenu(imageSelected);
    for (const id of ['trace-image', 'adjust-image', 'save-processed-bitmap', 'remove-image-mask']) expect(item(id), id).toBeInTheDocument();
  });

  it('13.6 the node tool adds "Extract Selected Nodes to New Path"', async () => {
    await openCanvasMenu(() => { rectSelected(); useUiStore.getState().setActiveTool('node'); });
    expect(item('extract-nodes-to-path')).toHaveTextContent('Extract Selected Nodes to New Path');
  });

  it('Task 3: menus get role="menu"/"menuitem", Select Similar is disabled with nothing selected, and Extract Nodes uses a locale key', async () => {
    await openCanvasMenu(lineLayer);
    const menu = screen.getByRole('menu');
    expect(menu).toBe(screen.getByTestId('context-menu'));
    expect(within(menu).getByRole('menuitem', { name: /^Cut/ })).toBe(item('cut'));
    expect(item('windows')).toHaveAttribute('aria-haspopup', 'menu');
    expect(item('select-similar')).toBeDisabled();
    await act(async () => { fireEvent.mouseEnter(item('select-similar').parentElement!); await new Promise((r) => setTimeout(r, 150)); });
    expect(screen.queryByTestId('context-submenu')).toBeNull();
    await act(async () => { fireEvent.mouseEnter(item('windows').parentElement!); await new Promise((r) => setTimeout(r, 150)); });
    expect(within(screen.getByTestId('context-submenu')).getByRole('menuitemcheckbox', { name: /Side Panels/ })).toHaveAttribute('aria-checked');
  });

  it('Task 3: Extract Selected Nodes uses the menus.edit locale key, so it follows the language', async () => {
    const i18n = (await import('../../../../i18n')).default;
    await act(async () => { await i18n.changeLanguage('de'); });
    try {
      await openCanvasMenu(() => { rectSelected(); useUiStore.getState().setActiveTool('node'); });
      expect(item('extract-nodes-to-path')).toHaveTextContent(i18n.t('menus.edit.extract_selected_nodes_to_path'));
      expect(item('extract-nodes-to-path')).toHaveTextContent('Ausgewählte Knoten in neuen Pfad extrahieren');
    } finally {
      await act(async () => { await i18n.changeLanguage('en'); });
    }
  });
});

describe('Design parity: canvas overlays (13.2, 13.3, 13.4)', () => {
  it('13.2 the group isolation breadcrumb: Canvas, group crumb and exit', async () => {
    const group = rect({ id: GROUP_ID, name: 'Group 1', data: { type: 'group', children: [] } as ProjectObject['data'] });
    await act(async () => { render(<SelectionIsolationBreadcrumb path={[GROUP_ID]} objects={[group]} onNavigate={vi.fn()} onExit={vi.fn()} />); });
    expect(screen.getByRole('button', { name: 'Canvas' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Group 1' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Exit group isolation' })).toBeInTheDocument();
  });

  it('13.3 the overlap picker: listbox, options with the topmost marker and the hint', async () => {
    const objects = [rect({ id: 'a', name: 'Front' }), rect({ id: 'b', name: 'Back' })];
    const layers = [{ id: 'layer-line', name: 'Cut Layer', color_tag: '#ff0000' }] as never;
    await act(async () => { render(<SelectionPickerPopover x={10} y={10} objectIds={['a', 'b']} objects={objects} layers={layers} viewportWidth={800} viewportHeight={600} onSelect={vi.fn()} onClose={vi.fn()} />); });
    const list = screen.getByRole('listbox', { name: 'Choose overlapping object' });
    const options = within(list).getAllByRole('option');
    expect(options).toHaveLength(2);
    expect(options[0]).toHaveTextContent('Front');
    expect(within(options[0]).getByText('Top')).toBeInTheDocument();
    expect(within(list).getByText(/Esc closes/)).toBeInTheDocument();
  });

  it('13.4 the inline text editor, with the box frame and resize handle for box text', async () => {
    await renderSurface(() => {
      textSelected();
      useProjectStore.setState((s) => ({ project: { ...s.project!, objects: s.project!.objects.map((o) => ({ ...o, data: makeTextObjectData({ content: 'Hello', max_width: 40 }) })) } }));
      useUiStore.setState({ textEditObjectId: TEXT_ID });
    }, <TextEditOverlay vp={{ offset: { x: 200, y: 200 }, zoom: 100, canvasWidth: 800, canvasHeight: 600 } as never} />);
    expect(screen.getByRole('textbox', { name: 'Edit text' })).toHaveValue('Hello');
    expect(screen.getByTestId('text-area-frame')).toBeInTheDocument();
    expect(screen.getByTestId('text-area-resize-handle')).toHaveAttribute('role', 'separator');
  });

  it('Task 12: the breadcrumb is a named navigation landmark and the picker heading drops uppercase', async () => {
    const group = rect({ id: GROUP_ID, name: 'Group 1', data: { type: 'group', children: [] } as ProjectObject['data'] });
    const onNavigate = vi.fn();
    const onExit = vi.fn();
    const { unmount } = render(<SelectionIsolationBreadcrumb path={[GROUP_ID]} objects={[group]} onNavigate={onNavigate} onExit={onExit} />);
    const nav = screen.getByRole('navigation', { name: 'Group isolation' });
    expect(nav.className).toContain('bg-bb-surface-elevated');
    expect(nav.className).toContain('shadow-bb-popover');
    expect(within(nav).getByRole('button', { name: 'Group 1' })).toHaveAttribute('aria-current', 'location');
    fireEvent.click(within(nav).getByRole('button', { name: 'Canvas' }));
    expect(onNavigate).toHaveBeenCalledWith(0);
    fireEvent.click(within(nav).getByRole('button', { name: 'Exit group isolation' }));
    expect(onExit).toHaveBeenCalledTimes(1);
    unmount();

    const objects = [rect({ id: 'a', name: 'Front' }), rect({ id: 'b', name: 'Back' })];
    const layers = [{ id: 'layer-line', name: 'Cut Layer', color_tag: '#ff0000' }] as never;
    const onSelect = vi.fn();
    await act(async () => { render(<SelectionPickerPopover x={10} y={10} objectIds={['a', 'b']} objects={objects} layers={layers} viewportWidth={800} viewportHeight={600} onSelect={onSelect} onClose={vi.fn()} />); });
    const list = screen.getByRole('listbox', { name: 'Choose overlapping object' });
    expect(list.className).toContain('bg-bb-surface-elevated');
    expect(list.className).toContain('rounded-bb-panel');
    const heading = within(list).getByText('Choose overlapping object');
    expect(heading.className).not.toMatch(/uppercase|tracking-\[|text-bb-accent/);
    expect(within(list).getByText('Top').className).not.toContain('uppercase');
    fireEvent.click(within(list).getAllByRole('option')[1]);
    expect(onSelect).toHaveBeenCalledWith('b');
  });
  it('Task 10: the text box resize handle is named with panels.text_properties.box_width', async () => {
    await renderSurface(() => {
      textSelected();
      useProjectStore.setState((s) => ({ project: { ...s.project!, objects: s.project!.objects.map((o) => ({ ...o, data: makeTextObjectData({ content: 'Hello', max_width: 40 }) })) } }));
      useUiStore.setState({ textEditObjectId: TEXT_ID });
    }, <TextEditOverlay vp={{ offset: { x: 200, y: 200 }, zoom: 100, canvasWidth: 800, canvasHeight: 600 } as never} />);
    expect(screen.getByRole('separator', { name: 'Box width' })).toBe(screen.getByTestId('text-area-resize-handle'));
  });
});

describe('Design parity: layer menus in the tab strip (10.16, 10.17, 13.7)', () => {
  it('10.16 the layer tab menu with every entry', async () => {
    await renderDesign(rectSelected);
    await act(async () => { fireEvent.contextMenu(screen.getByTestId('layer-tab')); });
    expect(item('toggle-enabled')).toHaveTextContent('Disable');
    expect(item('toggle-visible')).toHaveTextContent('Hide');
    for (const id of ['disable-all-but-this', 'hide-all-but-this', 'select-layer-objects', 'move-selection-here', 'flash-layer', 'copy-settings', 'paste-settings', 'rename', 'toggle-lock-objects', 'delete-layer']) {
      expect(item(id), id).toBeInTheDocument();
    }
    expect(item('paste-settings')).toBeDisabled();
    expect(item('move-selection-here')).toBeDisabled();
  });

  it('10.16 a tool layer disables Disable and Copy Settings', async () => {
    await renderDesign(toolLayer);
    await act(async () => { fireEvent.contextMenu(screen.getByTestId('layer-tab')); });
    expect(item('toggle-enabled')).toBeDisabled();
    expect(item('copy-settings')).toBeDisabled();
  });

  it('10.17 the strip background menu', async () => {
    await renderDesign(lineLayer);
    await act(async () => { fireEvent.contextMenu(screen.getByTestId('layer-tab').closest('[role="tablist"]')!); });
    for (const id of ['enable-all', 'disable-all', 'invert-enabled', 'show-all', 'hide-all', 'invert-visibility', 'sort-cuts-last']) {
      expect(item(id), id).toBeInTheDocument();
    }
  });
});

describe('Design parity: import drop overlay (13.9)', () => {
  it('13.9 dragging a supported file over the canvas shows "Drop files to import"', async () => {
    await renderDesign(lineLayer);
    const surface = screen.getByTestId('canvas-stub');
    const dataTransfer = { files: [new File(['0\nSECTION'], 'drawing.dxf')], items: [], types: ['Files'] };
    await act(async () => { fireEvent.dragEnter(surface, { dataTransfer }); });
    expect(screen.getByText('Drop files to import')).toBeInTheDocument();
  });
});

describe('Design parity: status bar readouts (13.10)', () => {
  it('13.10 selection bounds and the zoom buttons', async () => {
    await renderDesign(rectSelected);
    expect(screen.getByTestId('selection-bounds')).toHaveTextContent('1 obj');
    expect(screen.getByRole('button', { name: 'Zoom out' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /^\d+%$/ })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Zoom in' })).toBeInTheDocument();
  });

  it('13.10 the measure tool shows the measurement status readout', async () => {
    await renderDesign(() => {
      rectSelected();
      useUiStore.getState().setActiveTool('measure');
      useMeasurementStore.getState().setDraft({ start: { x: 0, y: 0 }, end: { x: 3, y: 4 }, dxMm: 3, dyMm: 4, lengthMm: 5, angleDeg: 53.1 });
    });
    expect(screen.getByTestId('measurement-status')).toHaveTextContent('len: 5.0 mm');
    expect(screen.queryByTestId('selection-bounds')).toBeNull();
  });
});

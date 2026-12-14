/**
 * Design mode parity, rails and side panels (parity Part 12): the tool rail
 * and shape flyout, the modifiers rail, the library drawer, Art Library,
 * connected libraries, Outliner, Project Notes, and one presence check each
 * for the stage 4 surfaces (Material Library tab body, Connection Diagnostics).
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, screen, within } from '@testing-library/react';
import { useArtLibraryStore } from '../../../../stores/artLibraryStore';
import { useProjectStore } from '../../../../stores/projectStore';
import { useUiStore } from '../../../../stores/uiStore';
import type { LoadedArtLibrary } from '../../../../types/artLibrary';
import {
  button,
  groupSelected,
  lineLayer,
  multiSelected,
  noProject,
  rectSelected,
  renderDesign,
  resetDesignStores,
  showDesignPanel,
} from './fixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null), convertFileSrc: (p: string) => p }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ onDragDropEvent: vi.fn(async () => () => {}) }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ onDragDropEvent: vi.fn(async () => () => {}), listen: vi.fn(async () => () => {}) }) }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn(), save: vi.fn() }));
vi.mock('../../../canvas/Canvas', () => ({ Canvas: () => <div data-testid="canvas-stub" /> }));

afterEach(() => resetDesignStores());

const library = (): LoadedArtLibrary => ({
  format_version: 'bbart/v1',
  library_id: 'library-1',
  name: 'Projects and Art',
  path: '/tmp/Projects and Art.bbart',
  items: [{
    id: 'item-1', kind: 'external_file', name: 'Kerf card', category: 'General', tags: [],
    source_filename: 'kerf.svg', media_type: 'image/svg+xml', data: 'abc', created_at: '2026-01-01T00:00:00Z',
  }],
});

function withArtLibrary(fixture: () => void, libraries: LoadedArtLibrary[] = [library()]) {
  return () => {
    fixture();
    useArtLibraryStore.setState({ libraries, selectedLibraryId: libraries[0]?.library_id ?? null, loadLibraries: vi.fn().mockResolvedValue(undefined) });
  };
}

async function openDrawer() {
  await act(async () => { fireEvent.click(button('Library')); });
  return within(screen.getByTestId('library-drawer'));
}

describe('Design parity: tool rail (12.1)', () => {
  it('12.1 every rail button by name, Select active, no Laser Position', async () => {
    await renderDesign(lineLayer);
    for (const name of ['Library', 'Select', 'Draw', 'Rectangle', 'Text', 'Node Edit', 'Trim', 'Tabs', 'Warp', 'Measure']) {
      expect(button(name), name).toBeEnabled();
    }
    // Task 4 marks the active tool with aria-pressed; today IconButton's active classes mark it.
    expect(button('Select')).toHaveClass('bg-bb-accent/15', 'text-bb-accent');
    expect(button('Draw')).not.toHaveClass('bg-bb-accent/15');
    expect(screen.queryByRole('button', { name: 'Laser Position' })).toBeNull();
    expect(document.querySelector('[data-icon="library-archive"]')).not.toBeNull();
  });

  it('12.1 the shape flyout opens from the corner arrow with all eight shapes', async () => {
    await renderDesign(lineLayer);
    // Task 4 gives the corner arrow a name and the flyout role="menu"; today the arrow is the span after the label.
    const trigger = button('Rectangle');
    const arrow = trigger.querySelector('span:last-child') as HTMLElement;
    await act(async () => { fireEvent.pointerDown(arrow); fireEvent.click(arrow); });
    // The flyout is a portal on document.body with no role or test id yet (Task 4); find it through an item only it has.
    const flyout = screen.getByRole('button', { name: 'Ellipse' }).parentElement as HTMLElement;
    expect(flyout).not.toContainElement(trigger);
    expect(within(flyout).getAllByRole('button').map((b) => b.textContent)).toEqual(
      ['Rectangle', 'Ellipse', 'Triangle', 'Pentagon', 'Polygon', 'Octagon', 'Star', 'Dual Star'],
    );
  });

  it.todo('Task 4: the shape split button opens with Enter/Space and the flyout is a keyboard menu (role="menu")');
});

describe('Design parity: modifiers rail (12.2)', () => {
  it('12.2 nothing selected: every modifier disabled', async () => {
    await renderDesign(lineLayer);
    for (const name of ['Offset', 'Grid Array', 'Circular Array', 'Set Start Point', 'Radius Tool']) expect(button(name), name).toBeDisabled();
  });

  it('12.2 one rectangle: every modifier enabled', async () => {
    await renderDesign(rectSelected);
    for (const name of ['Offset', 'Grid Array', 'Circular Array', 'Set Start Point', 'Radius Tool']) expect(button(name), name).toBeEnabled();
  });

  it('12.2 several objects: Set Start Point and Radius Tool need one vector', async () => {
    await renderDesign(multiSelected);
    expect(button('Offset')).toBeEnabled();
    expect(button('Set Start Point')).toBeDisabled();
    expect(button('Radius Tool')).toBeDisabled();
  });

  it('12.2 Offset opens the Properties modifier section', async () => {
    await renderDesign(rectSelected);
    await act(async () => { fireEvent.click(button('Offset')); });
    expect(screen.getByTestId('offset-properties-section')).toBeInTheDocument();
  });
});

describe('Design parity: library drawer (12.3) and Art Library (12.4)', () => {
  it('12.3 the drawer: four tabs, Close, content panel and Manage connections', async () => {
    await renderDesign(withArtLibrary(lineLayer));
    const drawer = await openDrawer();
    expect(drawer.getByRole('tab', { name: 'Art Library' })).toHaveAttribute('aria-selected', 'true');
    expect(drawer.getByTestId('library-tab-materials')).toHaveTextContent('Material Library');
    expect(drawer.getByTestId('library-tab-craftgineer')).toHaveTextContent('Craftgineer');
    expect(drawer.getByTestId('library-tab-printcutcarve')).toHaveTextContent('PrintCutCarve');
    expect(drawer.getByRole('tabpanel')).toBeInTheDocument();
    expect(drawer.getByRole('button', { name: 'Close' })).toBeInTheDocument();
    expect(drawer.getByRole('button', { name: 'Manage connections' })).toBeInTheDocument();
  });

  it('12.3 Manage connections shows the provider group', async () => {
    await renderDesign(withArtLibrary(lineLayer));
    const drawer = await openDrawer();
    await act(async () => { fireEvent.click(drawer.getByRole('button', { name: 'Manage connections' })); });
    const group = drawer.getByRole('group', { name: 'Manage connections' });
    expect(within(group).getByRole('button', { name: 'Craftgineer' })).toHaveAttribute('aria-pressed', 'true');
    expect(within(group).getByRole('button', { name: 'PrintCutCarve' })).toHaveAttribute('aria-pressed', 'false');
  });

  it('12.4 Art Library: library list, actions, browser, search, icon size and help', async () => {
    await renderDesign(withArtLibrary(lineLayer));
    const drawer = await openDrawer();
    const list = within(drawer.getByTestId('art-library-libraries'));
    expect(list.getByText('Art Library')).toBeInTheDocument();
    expect(list.getByRole('button', { name: 'New Library' })).toBeInTheDocument();
    expect(list.getByRole('button', { name: 'Load Library' })).toBeInTheDocument();
    expect(list.getByText('Projects and Art')).toBeInTheDocument();
    expect(list.getByRole('button', { name: 'Unload Library: Projects and Art' })).toBeInTheDocument();
    expect(drawer.getByText('Graphic')).toBeInTheDocument();
    expect(drawer.getByRole('button', { name: 'Import' })).toBeEnabled();
    expect(drawer.getByRole('button', { name: 'Import Graphic from Project' })).toBeEnabled();
    expect(drawer.getByPlaceholderText('Search...')).toBeInTheDocument();
    expect(drawer.getByTestId('art-library-icon-size')).toHaveAttribute('type', 'range');
    expect(drawer.getByTestId('art-library-icon-size-readout')).toHaveTextContent('128 x 128');
    expect(drawer.getByTestId('art-library-help')).toHaveTextContent('Drag artwork onto the canvas');
    expect(drawer.getByTestId('art-item-item-1')).toHaveAttribute('role', 'listitem');
    expect(drawer.getByTestId('art-item-delete-item-1')).toHaveAccessibleName('Delete Artwork Item: Kerf card');
  });

  it('12.4 item menu, library menu and empty-area menu entries', async () => {
    await renderDesign(withArtLibrary(lineLayer));
    const drawer = await openDrawer();
    await act(async () => { fireEvent.contextMenu(drawer.getByTestId('art-item-item-1')); });
    for (const id of ['art-insert', 'art-add-selection', 'art-rename', 'art-delete']) {
      expect(screen.getByTestId(`context-menu-item-${id}`), id).toBeInTheDocument();
    }
    await act(async () => { fireEvent.keyDown(document, { key: 'Escape' }); });
    await act(async () => { fireEvent.contextMenu(within(drawer.getByTestId('art-library-libraries')).getByText('Projects and Art')); });
    for (const id of ['library-rename', 'library-save-as', 'library-delete']) {
      expect(screen.getByTestId(`context-menu-item-${id}`), id).toBeInTheDocument();
    }
  });

  it('12.4 the rename dialog with its input, Cancel and Save', async () => {
    await renderDesign(withArtLibrary(lineLayer));
    const drawer = await openDrawer();
    await act(async () => { fireEvent.contextMenu(drawer.getByTestId('art-item-item-1')); });
    await act(async () => { fireEvent.click(screen.getByTestId('context-menu-item-art-rename')); });
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).getByTestId('art-library-rename-input')).toHaveValue('Kerf card');
    expect(within(dialog).getByRole('button', { name: 'Cancel' })).toBeInTheDocument();
    expect(within(dialog).getByRole('button', { name: 'Save' })).toBeInTheDocument();
  });

  it('12.4 empty states: no libraries, then no items', async () => {
    await renderDesign(withArtLibrary(lineLayer, []));
    const drawer = await openDrawer();
    expect(drawer.getByText('No libraries loaded.')).toBeInTheDocument();
    expect(drawer.getByText('Create or load a .bbart library to begin.')).toBeInTheDocument();
    expect(drawer.getByRole('button', { name: 'Import' })).toBeDisabled();
  });

  it('12.4 the dockable Art Library panel renders the same browser', async () => {
    await renderDesign(withArtLibrary(lineLayer), { panel: 'art_library' });
    expect(screen.getByTestId('art-library-libraries')).toBeInTheDocument();
  });

  it('12.3 stage 4 surface: the Material Library tab body renders', async () => {
    await renderDesign(withArtLibrary(lineLayer));
    const drawer = await openDrawer();
    await act(async () => { fireEvent.click(drawer.getByTestId('library-tab-materials')); });
    expect(drawer.getByTestId('library-tab-materials')).toHaveAttribute('aria-selected', 'true');
    expect(drawer.getByRole('tabpanel').childElementCount).toBeGreaterThan(0);
  });

  it.todo('Task 13: the drawer tabs become the shared TabBar and the art search gets an accessible name');
});

describe('Design parity: connected libraries (12.5)', () => {
  it('12.5 the Craftgineer tab shows the connect screen while disconnected', async () => {
    await renderDesign(withArtLibrary(lineLayer));
    const drawer = await openDrawer();
    await act(async () => { fireEvent.click(drawer.getByTestId('library-tab-craftgineer')); });
    expect(drawer.getByRole('heading', { name: 'Craftgineer connection' })).toBeInTheDocument();
    expect(drawer.getByRole('button', { name: 'Connect Craftgineer' })).toBeInTheDocument();
    expect(drawer.getByRole('checkbox', { name: 'Remember this account securely on this computer' })).toBeInTheDocument();
  });

  it('12.5 the PrintCutCarve tab shows its connect screen', async () => {
    await renderDesign(withArtLibrary(lineLayer));
    const drawer = await openDrawer();
    await act(async () => { fireEvent.click(drawer.getByTestId('library-tab-printcutcarve')); });
    expect(drawer.getByRole('heading', { name: 'PrintCutCarve connection' })).toBeInTheDocument();
    expect(drawer.getByRole('button', { name: 'Connect PrintCutCarve' })).toBeInTheDocument();
  });
});

describe('Design parity: Outliner (12.7)', () => {
  it('12.7 no project', async () => {
    await renderDesign(noProject, { panel: 'outliner' });
    expect(within(screen.getByTestId('panel-zone-top-right')).getByText('No project')).toBeInTheDocument();
  });

  it('12.7 summary, help, tree, layer row with its controls and object rows', async () => {
    await renderDesign(groupSelected, { panel: 'outliner' });
    expect(screen.getByText('1 layers · 3 objects')).toBeInTheDocument();
    expect(screen.getByTestId('outliner-help')).toHaveTextContent('Drag to reorder or move.');
    const tree = screen.getByRole('tree', { name: 'Outliner' });
    const layerRow = within(tree).getByTestId('outliner-layer-layer-line');
    expect(layerRow).toHaveAttribute('role', 'treeitem');
    expect(within(layerRow).getByRole('button', { name: 'Collapse layer' })).toBeInTheDocument();
    expect(within(layerRow).getByRole('img', { name: 'Mode: Line' })).toBeInTheDocument();
    expect(within(layerRow).getByRole('button', { name: 'Hide layer' })).toBeInTheDocument();
    const group = within(tree).getByTestId('outliner-object-obj-group');
    expect(group).toHaveAttribute('aria-selected', 'true');
    expect(within(group).getByRole('button', { name: 'Expand group' })).toBeInTheDocument();
    expect(within(group).getByRole('button', { name: 'Hide object' })).toBeInTheDocument();
    expect(within(group).getByRole('button', { name: 'Lock object' })).toBeInTheDocument();
  });

  it('12.7 double-click renames a layer and an object inline', async () => {
    await renderDesign(rectSelected, { panel: 'outliner' });
    await act(async () => { fireEvent.doubleClick(within(screen.getByTestId('outliner-layer-layer-line')).getByText('Cut Layer')); });
    expect(screen.getByTestId('outliner-layer-rename-input')).toHaveValue('Cut Layer');
    await act(async () => { fireEvent.keyDown(screen.getByTestId('outliner-layer-rename-input'), { key: 'Escape' }); });
    await act(async () => { fireEvent.doubleClick(within(screen.getByTestId('outliner-object-obj-rect')).getByText('Rect 1')); });
    expect(screen.getByTestId('outliner-object-rename-input')).toHaveValue('Rect 1');
  });

  it('12.7 an empty layer shows "No objects"', async () => {
    await renderDesign(() => {
      lineLayer();
      useProjectStore.setState((s) => ({ project: { ...s.project!, objects: [] } }));
    }, { panel: 'outliner' });
    expect(screen.getByText('No objects')).toBeInTheDocument();
  });
});

describe('Design parity: Project Notes (12.8) and Connection Diagnostics (12.9)', () => {
  it('12.8 no project', async () => {
    await renderDesign(noProject, { panel: 'notes' });
    expect(within(screen.getByTestId('panel-zone-top-right')).getByText('No project')).toBeInTheDocument();
  });

  it('12.8 the notes textarea and Save', async () => {
    await renderDesign(lineLayer, { panel: 'notes' });
    expect(screen.getByRole('textbox', { name: 'Project Notes' })).toHaveAttribute('data-testid', 'notes-textarea');
    expect(screen.getByTestId('notes-textarea')).toHaveAttribute('placeholder', 'Add notes about this project...');
    expect(screen.getByTestId('notes-save')).toBeDisabled();
  });

  it('12.9 stage 4 surface: Connection Diagnostics renders its panel body', async () => {
    await renderDesign(lineLayer);
    await showDesignPanel('connection_diagnostics');
    expect(screen.getByRole('button', { name: 'Refresh diagnostics' })).toBeInTheDocument();
  });

  it('library drawer is absent in Run mode', async () => {
    await renderDesign(lineLayer);
    await act(async () => {
      useUiStore.getState().setWorkspaceMode('run');
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(screen.queryByRole('button', { name: 'Library' })).toBeNull();
  });
});

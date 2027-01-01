import { artLibraryService } from '../../../services/artLibraryService';
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { render, screen, fireEvent, waitFor, act, createEvent } from '@testing-library/react';
import { open, save } from '@tauri-apps/plugin-dialog';

import { ArtLibraryPanel } from '../ArtLibraryPanel';
import { ART_LIBRARY_DRAG_MIME } from '../../shared/artLibraryDragData';
import { useArtLibraryStore } from '../../../stores/artLibraryStore';
import { useProjectStore } from '../../../stores/projectStore';
import type { ArtLibraryItem, LoadedArtLibrary } from '../../../types/artLibrary';
import { makeLayer, makeProject } from '../../../test-utils/projectFixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockReturnValue(new Promise(() => {})),
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: vi.fn(),
  save: vi.fn(),
}));

vi.mock('../../../services/artLibraryService', () => ({
  artLibraryService: {
    getArtLibraries: vi.fn().mockResolvedValue({ libraries: [], warnings: [] }),
    createArtLibrary: vi.fn(),
    importFolder: vi.fn(),
    loadArtLibrary: vi.fn(),
    unloadArtLibrary: vi.fn(),
    saveArtLibraryAs: vi.fn(),
    renameArtLibrary: vi.fn(),
    deleteArtLibrary: vi.fn(),
    addArtLibraryItem: vi.fn(),
    addSelectionToArtLibrary: vi.fn(),
    renameArtLibraryItem: vi.fn(),
    removeArtLibraryItem: vi.fn(),
    commitArtLibraryThumbnail: vi.fn(),
    moveArtLibraryItem: vi.fn(),
    insertArtLibraryItemToProject: vi.fn(),
  },
}));

function makeItem(overrides: Partial<ArtLibraryItem> = {}): ArtLibraryItem {
  return {
    id: 'item-1',
    kind: 'external_file',
    name: 'Test -Kerf width card',
    category: 'General',
    tags: ['kerf'],
    source_filename: 'test-kerf.svg',
    media_type: 'image/svg+xml',
    data: 'abc',
    created_at: '2026-01-01T00:00:00Z',
    ...overrides,
  };
}

function makeSnapshotItem(overrides: Partial<ArtLibraryItem> = {}): ArtLibraryItem {
  return makeItem({
    id: 'snapshot-1',
    kind: 'selection_snapshot',
    name: 'General Text',
    media_type: 'application/vnd.beambench.art-snapshot+json',
    data: btoa(JSON.stringify({
      format_version: 'bbart/snapshot-v1',
      objects: [
        {
          id: 'obj-1',
          layer_id: 'layer-1',
          z_index: 0,
          name: 'Text',
          locked: false,
          hidden: false,
          transform: { a: 1, b: 0, c: 0, d: 1, tx: 0, ty: 0 },
          bounds: { min: { x: 0, y: 0 }, max: { x: 25.4, y: 25.4 } },
          data: { type: 'shape', kind: 'rectangle', width: 25.4, height: 25.4, corner_radius: 0 },
        },
      ],
      layer_templates: [],
      assets: [],
      source_text_metadata: [],
    })),
    ...overrides,
  });
}

function makeLibrary(overrides: Partial<LoadedArtLibrary> = {}): LoadedArtLibrary {
  return {
    format_version: 'bbart/v1',
    library_id: 'library-1',
    name: 'Projects and Art',
    items: [makeItem()],
    path: '/tmp/Projects and Art.bbart',
    ...overrides,
  };
}

beforeEach(() => {
  vi.mocked(open).mockReset();
  vi.mocked(save).mockReset();
  const storage = new Map<string, string>();
  Object.defineProperty(window, 'localStorage', {
    configurable: true,
    value: {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: (key: string, value: string) => {
        storage.set(key, String(value));
      },
      removeItem: (key: string) => {
        storage.delete(key);
      },
      clear: () => {
        storage.clear();
      },
    },
  });
  useArtLibraryStore.setState((state) => ({
    ...state,
    libraries: [],
    selectedLibraryId: null,
    searchQuery: '',
    selectedCategory: null,
    dragState: null,
    loadLibraries: vi.fn().mockResolvedValue(undefined),
  }));
  useProjectStore.setState({
    project: null,
    selectedLayerId: null,
    selectedObjectIds: [],
  });
});

async function renderPanel(
  storeOverrides?: Partial<ReturnType<typeof useArtLibraryStore.getState>>,
) {
  if (storeOverrides) {
    act(() => {
      useArtLibraryStore.setState((state) => ({ ...state, ...storeOverrides }));
    });
  }
  await act(async () => {
    render(<ArtLibraryPanel />);
  });
}

describe('ArtLibraryPanel', () => {
  it('renders the consolidated library and artwork sections', async () => {
    const library = makeLibrary({
      items: [makeSnapshotItem()],
    });
    await renderPanel({
      libraries: [library],
      selectedLibraryId: library.library_id,
    });

    expect(screen.getByTestId('art-library-list')).toBeDefined();
    expect(screen.getByPlaceholderText('Search...')).toBeDefined();
    expect(screen.getByTestId('art-library-icon-size')).toBeDefined();
    expect(screen.getByTestId('art-library-icon-size-readout').textContent).toBe('128 x 128');
    expect(screen.getByTestId('art-library-help').textContent).toContain('Drag artwork onto the canvas');
    expect(screen.getByText('Art Library')).toBeDefined();
    expect(screen.getByText('Graphic')).toBeDefined();
    expect(screen.queryByText('No graphic selected')).toBeNull();
    expect(screen.queryByText('Add Graphic to Project')).toBeNull();
    expect(screen.queryByDisplayValue('All')).toBeNull();
  });

  it('places compact library and artwork actions beside their sections', async () => {
    const library = makeLibrary();
    await renderPanel({
      libraries: [library],
      selectedLibraryId: library.library_id,
    });

    expect(screen.getByRole('button', { name: 'New Library' }).querySelector('svg')).not.toBeNull();
    expect(screen.getByRole('button', { name: 'Load Library' }).querySelector('svg')).not.toBeNull();
    expect(screen.getByRole('button', { name: 'Unload Library: Projects and Art' }).querySelector('svg')).not.toBeNull();
    expect(screen.getByRole('button', { name: 'Import' }).querySelector('svg')).not.toBeNull();
    expect(screen.getByRole('button', { name: 'Import Graphic from Project' }).querySelector('svg')).not.toBeNull();
    expect(screen.queryByText('Add Graphic to Project')).toBeNull();
  });

  it('keeps library and artwork management available without an item selection', async () => {
    const library = makeLibrary();
    await renderPanel({
      libraries: [library],
      selectedLibraryId: library.library_id,
    });

    expect((screen.getByRole('button', { name: 'Unload Library: Projects and Art' }) as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByRole('button', { name: 'Import' }) as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByRole('button', { name: 'Import Graphic from Project' }) as HTMLButtonElement).disabled).toBe(false);
  });

  it('does not insert on item click when no project is open', async () => {
    const library = makeLibrary({
      items: [makeSnapshotItem()],
    });
    const insertToProject = vi.fn().mockResolvedValue(undefined);
    await renderPanel({
      libraries: [library],
      selectedLibraryId: library.library_id,
      insertToProject,
    } as never);

    fireEvent.click(screen.getByTestId('art-item-snapshot-1'));

    expect(insertToProject).not.toHaveBeenCalled();
    expect(screen.queryByText('Add Graphic to Project')).toBeNull();

    fireEvent.contextMenu(screen.getByTestId('art-item-snapshot-1'));
    await waitFor(() => {
      expect(screen.getByTestId('context-menu-item-art-insert')).toBeDefined();
    });
    expect((screen.getByTestId('context-menu-item-art-insert') as HTMLButtonElement).disabled).toBe(true);
  });

  it('disables unload when the active library has a save error and shows the error banner', async () => {
    const library = makeLibrary({ save_error: 'Permission denied' });
    await renderPanel({
      libraries: [library],
      selectedLibraryId: library.library_id,
    });

    expect(screen.getByText('Save failed: Permission denied')).toBeDefined();
    expect((screen.getByRole('button', { name: 'Unload Library: Projects and Art' }) as HTMLButtonElement).disabled).toBe(true);
  });

  it('opens Save As immediately when creating a new library', async () => {
    const createLibrary = vi.fn().mockResolvedValue(null);
    vi.mocked(save).mockResolvedValue('/tmp/New Shapes.bbart');
    await renderPanel({ createLibrary } as never);

    fireEvent.click(screen.getByRole('button', { name: 'New Library' }));

    await waitFor(() => {
      expect(save).toHaveBeenCalledWith({
        title: 'New Art Library',
        defaultPath: 'Untitled.bbart',
        filters: [{ name: 'Beam Bench Art Library', extensions: ['bbart'] }],
      });
    });
    expect(createLibrary).toHaveBeenCalledWith('/tmp/New Shapes.bbart', 'New Shapes');
  });

  it('keeps converted libraries closed until selected', async () => {
    const loadLibrary = vi.fn();
    vi.mocked(artLibraryService.importFolder).mockResolvedValueOnce({
      imported: ['/out/a.bbart', '/out/sub/b.bbart'], skipped: 1, failed: ['bad.lbart'],
    });
    await renderPanel({ loadLibrary } as never);
    fireEvent.click(screen.getByRole('button', { name: 'Import library folder' }));
    const list = await screen.findByLabelText('Open an imported library');
    expect(artLibraryService.importFolder).toHaveBeenCalledOnce();
    expect(loadLibrary).not.toHaveBeenCalled();
    fireEvent.click(list);
    fireEvent.click(screen.getByRole('option', { name: /sub\/b\.bbart/ }));
    expect(loadLibrary).toHaveBeenCalledWith('/out/sub/b.bbart');
  });

  it('converts imported art only after a new destination is selected', async () => {
    const loadLibrary = vi.fn().mockResolvedValue(null);
    vi.mocked(open).mockResolvedValue('/tmp/Shapes.lbart');
    vi.mocked(save).mockResolvedValueOnce(null).mockResolvedValueOnce('/tmp/Imported.bbart');
    await renderPanel({ loadLibrary } as never);
    const load = screen.getByRole('button', { name: 'Load Library' });
    fireEvent.click(load);
    await waitFor(() => expect(save).toHaveBeenCalledTimes(1));
    expect(loadLibrary).not.toHaveBeenCalled();
    fireEvent.click(load);
    await waitFor(() => expect(loadLibrary).toHaveBeenCalledWith('/tmp/Imported.bbart', '/tmp/Shapes.lbart'));
  });

  it('loads a library through the Load button', async () => {
    const loadLibrary = vi.fn().mockResolvedValue(null);
    vi.mocked(open).mockResolvedValue('/tmp/Loaded.bbart');
    await renderPanel({ loadLibrary } as never);

    fireEvent.click(screen.getByRole('button', { name: 'Load Library' }));

    await waitFor(() => {
      expect(open).toHaveBeenCalledWith({
        title: 'Load Art Library',
        multiple: false,
        filters: [{ name: 'Art libraries', extensions: ['bbart', 'lbart'] }],
      });
    });
    expect(loadLibrary).toHaveBeenCalledWith('/tmp/Loaded.bbart');
  });

  it('imports external artwork from the artwork header', async () => {
    const library = makeLibrary({ items: [] });
    const addFileItems = vi.fn().mockResolvedValue(undefined);
    vi.mocked(open).mockResolvedValue(['/tmp/library-art.tga', '/tmp/library-vector.svg']);
    await renderPanel({
      libraries: [library],
      selectedLibraryId: library.library_id,
      addFileItems,
    } as never);

    fireEvent.click(screen.getByRole('button', { name: 'Import' }));

    await waitFor(() => {
      expect(open).toHaveBeenCalledWith({
        title: 'Add Art Library Items',
        multiple: true,
        filters: [
          {
            name: 'Artwork',
            extensions: ['svg', 'png', 'jpg', 'jpeg', 'gif', 'bmp', 'webp', 'tif', 'tiff', 'tga', 'dxf', 'pdf', 'ai', 'eps'],
          },
        ],
      });
    });
    expect(addFileItems).toHaveBeenCalledWith(
      'library-1',
      [
        { filePath: '/tmp/library-art.tga', name: 'library-art' },
        { filePath: '/tmp/library-vector.svg', name: 'library-vector' },
      ],
      'General',
      [],
    );
  });

  it('captures project selection from the artwork header', async () => {
    const library = makeLibrary();
    const addSelectionItem = vi.fn().mockResolvedValue(undefined);
    await renderPanel({
      libraries: [library],
      selectedLibraryId: library.library_id,
      addSelectionItem,
    } as never);

    fireEvent.click(screen.getByRole('button', { name: 'Import Graphic from Project' }));

    await waitFor(() => {
      expect(addSelectionItem).toHaveBeenCalledWith('library-1', 'Selection', 'General', []);
    });
  });

  it('keeps item clicks inert and exposes artwork through drag-and-drop', async () => {
    const library = makeLibrary({
      items: [makeSnapshotItem()],
    });
    useProjectStore.setState({
      project: makeProject({
        layers: [makeLayer({ id: 'layer-1', name: 'Line', operation: 'line' })],
        objects: [],
        assets: [],
      }),
      selectedLayerId: 'layer-1',
      selectedObjectIds: [],
    });
    const insertToProject = vi.fn().mockResolvedValue(undefined);
    await renderPanel({
      libraries: [library],
      selectedLibraryId: library.library_id,
      insertToProject,
    } as never);

    fireEvent.click(screen.getByTestId('art-item-snapshot-1'));

    expect(insertToProject).not.toHaveBeenCalled();
    const setData = vi.fn();
    fireEvent.dragStart(screen.getByTestId('art-item-snapshot-1'), {
      dataTransfer: { effectAllowed: '', setData },
    });
    expect(setData).toHaveBeenCalledWith(
      ART_LIBRARY_DRAG_MIME,
      expect.any(String),
    );
    expect(useArtLibraryStore.getState().dragState).toEqual(expect.objectContaining({
      sourceLibraryId: 'library-1',
      itemId: 'snapshot-1',
    }));
    expect(screen.getAllByText('General Text')).toHaveLength(1);
    expect(screen.queryByText('25.4 mm x 25.4 mm')).toBeNull();
  });

  it('opens item deletion from the card corner control', async () => {
    const library = makeLibrary();
    await renderPanel({
      libraries: [library],
      selectedLibraryId: library.library_id,
    });

    fireEvent.click(screen.getByTestId('art-item-delete-item-1'));

    expect(screen.getByRole('dialog', { name: 'Delete Artwork Item' })).toBeDefined();
    expect(screen.getByText('Delete "Test -Kerf width card" from this library?')).toBeDefined();
  });

  it('persists icon size locally and restores the readout on remount', async () => {
    const library = makeLibrary();
    const { unmount } = render(<ArtLibraryPanel />);
    act(() => {
      useArtLibraryStore.setState((state) => ({
        ...state,
        libraries: [library],
        selectedLibraryId: library.library_id,
      }));
    });

    fireEvent.change(screen.getByTestId('art-library-icon-size'), { target: { value: '144' } });
    expect(screen.getByTestId('art-library-icon-size-readout').textContent).toBe('144 x 144');

    unmount();

    await renderPanel({
      libraries: [library],
      selectedLibraryId: library.library_id,
    });
    expect(screen.getByTestId('art-library-icon-size-readout').textContent).toBe('144 x 144');
  });

  it('shows item context actions including Add Selection to Library, Rename, and Delete', async () => {
    const library = makeLibrary();
    await renderPanel({
      libraries: [library],
      selectedLibraryId: library.library_id,
    });

    fireEvent.contextMenu(screen.getByText('Test -Kerf width card'));

    await waitFor(() => {
      expect(screen.getByTestId('context-menu')).toBeDefined();
    });
    expect(screen.getByTestId('context-menu-item-art-insert')).toBeDefined();
    expect(screen.getByTestId('context-menu-item-art-add-selection')).toBeDefined();
    expect(screen.getByTestId('context-menu-item-art-rename')).toBeDefined();
    expect(screen.getByTestId('context-menu-item-art-delete')).toBeDefined();
  });

  it('uses inline dialogs for rename and delete instead of browser globals', async () => {
    const library = makeLibrary();
    await renderPanel({
      libraries: [library],
      selectedLibraryId: library.library_id,
    });

    fireEvent.contextMenu(screen.getByText('Test -Kerf width card'));
    await waitFor(() => {
      expect(screen.getByTestId('context-menu-item-art-rename')).toBeDefined();
    });
    fireEvent.click(screen.getByTestId('context-menu-item-art-rename'));

    expect(screen.getByRole('dialog', { name: 'Rename Artwork Item' })).toBeDefined();
    expect((screen.getByTestId('art-library-rename-input') as HTMLInputElement).value).toBe('Test -Kerf width card');

    fireEvent.click(screen.getByText('Cancel'));
    fireEvent.contextMenu(screen.getByText('Test -Kerf width card'));
    await waitFor(() => {
      expect(screen.getByTestId('context-menu-item-art-delete')).toBeDefined();
    });
    fireEvent.click(screen.getByTestId('context-menu-item-art-delete'));
    expect(screen.getByRole('dialog', { name: 'Delete Artwork Item' })).toBeDefined();
  });

  it('keeps the empty state inside the browser area', async () => {
    const library = makeLibrary({ items: [] });
    await renderPanel({
      libraries: [library],
      selectedLibraryId: library.library_id,
    });

    expect(screen.getByText('No items in this library.')).toBeDefined();
    expect(screen.queryByText('Add File...')).toBeNull();
  });
});

describe('ArtLibraryPanel behaviour (characterisation, Task 13)', () => {
  const two = () => makeLibrary({ items: [makeItem(), makeItem({ id: 'item-2', name: 'Coaster', tags: [] })] });

  it('search writes the store query and filters by name and tag, then shows no matches', async () => {
    const library = two();
    await renderPanel({ libraries: [library], selectedLibraryId: library.library_id });
    const search = screen.getByPlaceholderText('Search...');
    fireEvent.change(search, { target: { value: 'coast' } });
    expect(useArtLibraryStore.getState().searchQuery).toBe('coast');
    expect(screen.queryByTestId('art-item-item-1')).toBeNull();
    expect(screen.getByTestId('art-item-item-2')).toBeDefined();
    fireEvent.change(search, { target: { value: 'kerf' } });
    expect(screen.getByTestId('art-item-item-1')).toBeDefined();
    fireEvent.change(search, { target: { value: 'zzz' } });
    expect(screen.getByText('No matching items.')).toBeDefined();
  });

  it('a thumbnail drag sets exactly the art library MIME, text/plain and the drag state; drag end clears it', async () => {
    const library = makeLibrary();
    await renderPanel({ libraries: [library], selectedLibraryId: library.library_id });
    const dataTransfer = { effectAllowed: '', setData: vi.fn() };
    fireEvent.dragStart(screen.getByTestId('art-item-item-1'), { dataTransfer });
    expect(dataTransfer.effectAllowed).toBe('copyMove');
    expect(dataTransfer.setData.mock.calls).toEqual([
      [ART_LIBRARY_DRAG_MIME, JSON.stringify({ sourceLibraryId: 'library-1', itemId: 'item-1' })],
      ['text/plain', 'item-1'],
    ]);
    expect(useArtLibraryStore.getState().dragState).toEqual({
      sourceLibraryId: 'library-1', itemId: 'item-1', dropEffect: 'copy', dropAllowed: true, targetLibraryId: null,
    });
    fireEvent.dragEnd(screen.getByTestId('art-item-item-1'));
    expect(useArtLibraryStore.getState().dragState).toBeNull();
  });

  it('dropping an item on another library row copies it, Shift moves it', async () => {
    const source = makeLibrary();
    const target = makeLibrary({ library_id: 'library-2', name: 'Second', items: [], path: '/tmp/Second.bbart' });
    const moveItem = vi.fn().mockResolvedValue(undefined);
    await renderPanel({ libraries: [source, target], selectedLibraryId: source.library_id, moveItem } as never);
    fireEvent.dragStart(screen.getByTestId('art-item-item-1'), { dataTransfer: { effectAllowed: '', setData: vi.fn() } });
    const row = screen.getByText('Second');
    fireEvent.dragOver(row, { dataTransfer: { dropEffect: '' } });
    expect(useArtLibraryStore.getState().dragState?.targetLibraryId).toBe('library-2');
    // jsdom's DragEvent has no shiftKey, so it is set on the event by hand.
    const drop = createEvent.drop(row);
    Object.defineProperty(drop, 'shiftKey', { value: true });
    fireEvent(row, drop);
    expect(moveItem).toHaveBeenCalledWith('library-1', 'item-1', 'library-2', true);
    expect(useArtLibraryStore.getState().dragState).toBeNull();
  });

  it('the item delete control asks first, Delete removes the item, Cancel keeps it', async () => {
    const library = makeLibrary();
    const removeItem = vi.fn().mockResolvedValue(true);
    await renderPanel({ libraries: [library], selectedLibraryId: library.library_id, removeItem } as never);
    fireEvent.click(screen.getByTestId('art-item-delete-item-1'));
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(removeItem).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId('art-item-delete-item-1'));
    const dialog = screen.getByRole('dialog', { name: 'Delete Artwork Item' });
    const buttons = Array.from(dialog.querySelectorAll('button')).map((b) => b.textContent);
    expect(buttons.slice(-2)).toEqual(['Cancel', 'Delete']);
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Delete' })); });
    expect(removeItem).toHaveBeenCalledWith('library-1', 'item-1');
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('rename: Enter saves the trimmed name, Escape cancels, an empty name does nothing', async () => {
    const library = makeLibrary();
    const renameItem = vi.fn().mockResolvedValue(true);
    await renderPanel({ libraries: [library], selectedLibraryId: library.library_id, renameItem } as never);
    const openRename = async () => {
      fireEvent.contextMenu(screen.getByTestId('art-item-item-1'));
      await waitFor(() => expect(screen.getByTestId('context-menu-item-art-rename')).toBeDefined());
      fireEvent.click(screen.getByTestId('context-menu-item-art-rename'));
      return screen.getByTestId('art-library-rename-input');
    };
    let input = await openRename();
    fireEvent.change(input, { target: { value: '   ' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(renameItem).not.toHaveBeenCalled();
    fireEvent.keyDown(input, { key: 'Escape' });
    expect(screen.queryByRole('dialog')).toBeNull();
    input = await openRename();
    fireEvent.change(input, { target: { value: '  Renamed  ' } });
    await act(async () => { fireEvent.keyDown(input, { key: 'Enter' }); });
    expect(renameItem).toHaveBeenCalledWith('library-1', 'item-1', 'Renamed');
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('rename: plain keys typed in the name field stay in the dialog, modifier chords pass', async () => {
    const library = makeLibrary();
    await renderPanel({ libraries: [library], selectedLibraryId: library.library_id } as never);
    fireEvent.contextMenu(screen.getByTestId('art-item-item-1'));
    await waitFor(() => expect(screen.getByTestId('context-menu-item-art-rename')).toBeDefined());
    fireEvent.click(screen.getByTestId('context-menu-item-art-rename'));
    const input = screen.getByTestId('art-library-rename-input');
    const appKeys = vi.fn();
    window.addEventListener('keydown', appKeys);
    try {
      for (const key of ['Delete', 'Backspace', 'ArrowLeft', 'ArrowRight', 'Home', 'x']) {
        fireEvent.keyDown(input, { key });
      }
      expect(appKeys).not.toHaveBeenCalled();
      expect(screen.getByRole('dialog')).toBeDefined();
      fireEvent.keyDown(input, { key: 'z', ctrlKey: true });
      expect(appKeys).toHaveBeenCalledTimes(1);
    } finally {
      window.removeEventListener('keydown', appKeys);
    }
  });

  it('library menu: rename, save as and delete call the store with the library', async () => {
    const library = makeLibrary();
    const renameLibrary = vi.fn().mockResolvedValue(true);
    const deleteLibrary = vi.fn().mockResolvedValue(true);
    const saveLibraryAs = vi.fn().mockResolvedValue(true);
    vi.mocked(save).mockResolvedValue('/tmp/Copy.bbart');
    await renderPanel({ libraries: [library], selectedLibraryId: library.library_id, renameLibrary, deleteLibrary, saveLibraryAs } as never);
    const menu = async (id: string) => {
      fireEvent.contextMenu(screen.getByText('Projects and Art'));
      await waitFor(() => expect(screen.getByTestId(`context-menu-item-${id}`)).toBeDefined());
      fireEvent.click(screen.getByTestId(`context-menu-item-${id}`));
    };
    await menu('library-rename');
    expect(screen.getByRole('dialog', { name: 'Rename Library' })).toBeDefined();
    fireEvent.change(screen.getByTestId('art-library-rename-input'), { target: { value: 'Shop' } });
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Save' })); });
    expect(renameLibrary).toHaveBeenCalledWith('library-1', 'Shop');
    await act(async () => { await menu('library-save-as'); });
    await waitFor(() => expect(saveLibraryAs).toHaveBeenCalledWith('library-1', '/tmp/Copy.bbart'));
    expect(save).toHaveBeenCalledWith({
      title: 'Save Art Library As',
      defaultPath: '/tmp/Projects and Art.bbart',
      filters: [{ name: 'Beam Bench Art Library', extensions: ['bbart'] }],
    });
    await menu('library-delete');
    expect(screen.getByText('Delete library "Projects and Art"?')).toBeDefined();
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Delete' })); });
    expect(deleteLibrary).toHaveBeenCalledWith('library-1');
  });

  it('a library row selects on click and unloads from its X; Insert into Project inserts the item', async () => {
    const first = makeLibrary();
    const second = makeLibrary({ library_id: 'library-2', name: 'Second', items: [], path: '/tmp/Second.bbart' });
    const unloadLibrary = vi.fn().mockResolvedValue(undefined);
    const insertToProject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject({ layers: [makeLayer({ id: 'layer-1' })], objects: [], assets: [] }) });
    await renderPanel({ libraries: [first, second], selectedLibraryId: first.library_id, unloadLibrary, insertToProject } as never);
    fireEvent.click(screen.getByText('Second'));
    expect(useArtLibraryStore.getState().selectedLibraryId).toBe('library-2');
    fireEvent.click(screen.getByRole('button', { name: 'Unload Library: Second' }));
    expect(unloadLibrary).toHaveBeenCalledWith('library-2');
    act(() => useArtLibraryStore.setState({ selectedLibraryId: 'library-1' }));
    fireEvent.contextMenu(screen.getByTestId('art-item-item-1'));
    await waitFor(() => expect(screen.getByTestId('context-menu-item-art-insert')).toBeDefined());
    fireEvent.click(screen.getByTestId('context-menu-item-art-insert'));
    expect(insertToProject).toHaveBeenCalledWith('library-1', 'item-1');
  });

  it('the empty-area menu offers Import, Add Selection and Save As', async () => {
    const library = makeLibrary({ items: [] });
    const addSelectionItem = vi.fn().mockResolvedValue(undefined);
    await renderPanel({ libraries: [library], selectedLibraryId: library.library_id, addSelectionItem } as never);
    fireEvent.contextMenu(screen.getByText('No items in this library.'));
    await waitFor(() => expect(screen.getByTestId('context-menu-item-art-add-file')).toBeDefined());
    expect(screen.getByTestId('context-menu-item-library-save-as')).toBeDefined();
    fireEvent.click(screen.getByTestId('context-menu-item-art-add-selection'));
    await waitFor(() => expect(addSelectionItem).toHaveBeenCalledWith('library-1', 'Selection', 'General', []));
  });

  it('the icon size slider keeps its range, step and test id', async () => {
    const library = makeLibrary();
    await renderPanel({ libraries: [library], selectedLibraryId: library.library_id });
    const slider = screen.getByTestId('art-library-icon-size');
    expect(slider).toHaveProperty('type', 'range');
    expect(slider.getAttribute('min')).toBe('96');
    expect(slider.getAttribute('max')).toBe('160');
    expect(slider.getAttribute('step')).toBe('8');
    expect(slider.className).toContain('bb-range');
  });
});

describe('ArtLibraryPanel new look (Task 13)', () => {
  it('the search field has a name and keeps typed keys away from window shortcuts', async () => {
    const library = makeLibrary();
    await renderPanel({ libraries: [library], selectedLibraryId: library.library_id });
    const search = screen.getByRole('textbox', { name: 'Search...' });
    const onWindowKey = vi.fn();
    window.addEventListener('keydown', onWindowKey);
    fireEvent.keyDown(search, { key: 'r' });
    fireEvent.keyDown(search, { key: 'Escape' });
    window.removeEventListener('keydown', onWindowKey);
    expect(onWindowKey).not.toHaveBeenCalled();
  });

  it('the icon size slider is named by its label', async () => {
    const library = makeLibrary();
    await renderPanel({ libraries: [library], selectedLibraryId: library.library_id });
    expect(screen.getByRole('slider', { name: 'Icon Size:' })).toHaveProperty('dataset.testid', 'art-library-icon-size');
  });

  it('the thumbnails are a list of named buttons inside draggable list items', async () => {
    const library = makeLibrary();
    await renderPanel({ libraries: [library], selectedLibraryId: library.library_id });
    const list = screen.getByRole('list');
    const item = screen.getByTestId('art-item-item-1');
    expect(list.contains(item)).toBe(true);
    expect(item.getAttribute('role')).toBe('listitem');
    expect(item.getAttribute('draggable')).toBe('true');
    const thumb = screen.getByRole('button', { name: 'Test -Kerf width card' });
    expect(item.contains(thumb)).toBe(true);
    expect(thumb.getAttribute('draggable')).toBeNull();
  });

  it('no library and no items use the shared empty state', async () => {
    await renderPanel();
    expect(screen.getByText('Create or load a .bbart library to begin.').tagName).toBe('STRONG');
    expect(screen.getByText('No libraries loaded.').tagName).toBe('STRONG');
  });

  it('the rename dialog is a shared dialog frame, focuses its input, and the delete dialog closes on Escape', async () => {
    const library = makeLibrary();
    await renderPanel({ libraries: [library], selectedLibraryId: library.library_id });
    fireEvent.contextMenu(screen.getByTestId('art-item-item-1'));
    await waitFor(() => expect(screen.getByTestId('context-menu-item-art-rename')).toBeDefined());
    fireEvent.click(screen.getByTestId('context-menu-item-art-rename'));
    expect(screen.getByRole('dialog').closest('[data-bb-dialog-frame]')).not.toBeNull();
    expect(document.activeElement).toBe(screen.getByTestId('art-library-rename-input'));
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    fireEvent.click(screen.getByTestId('art-item-delete-item-1'));
    expect(screen.getByRole('dialog', { name: 'Delete Artwork Item' })).toBeDefined();
    fireEvent.keyDown(document.activeElement ?? document.body, { key: 'Escape' });
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('the save error is an alert', async () => {
    const library = makeLibrary({ save_error: 'Permission denied' });
    await renderPanel({ libraries: [library], selectedLibraryId: library.library_id });
    expect(screen.getByRole('alert').textContent).toContain('Save failed: Permission denied');
  });
});

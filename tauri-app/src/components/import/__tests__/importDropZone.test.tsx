import { describe, it, expect, vi, afterEach } from 'vitest';
import { render, cleanup, fireEvent, waitFor, act } from '@testing-library/react';
import { ImportDropZone } from '../ImportDropZone';
import { useProjectStore } from '../../../stores/projectStore';
import { useArtLibraryStore } from '../../../stores/artLibraryStore';
import { makeLayer, makeProject } from '../../../test-utils/projectFixtures';

const tauriDragDrop = vi.hoisted(() => ({
  handler: null as
    | null
    | ((event: { payload: { type: string; paths?: string[] } }) => void | Promise<void>),
}));

vi.mock('@tauri-apps/api/webviewWindow', () => ({
  getCurrentWebviewWindow: () => ({
    onDragDropEvent: vi.fn(async (handler: typeof tauriDragDrop.handler) => {
      tauriDragDrop.handler = handler;
      return () => {
        tauriDragDrop.handler = null;
      };
    }),
  }),
}));

// Mock importService used by the store's import actions
const mockImportFilePaths = vi.fn().mockResolvedValue([]);
const mockImportFileData = vi.fn().mockResolvedValue([]);
const mockPickFiles = vi.fn().mockResolvedValue([]);
vi.mock('../../../services/importService', () => ({
  importService: {
    pickFiles: (...args: unknown[]) => mockPickFiles(...args),
    importFilePaths: (...args: unknown[]) => mockImportFilePaths(...args),
    importFileData: (...args: unknown[]) => mockImportFileData(...args),
    importGcodeFile: vi.fn(),
  },
}));

/** Matcher for the content-based payload HTML5 drops produce. */
const dataFiles = (names: string[]) =>
  names.map((filename) => expect.objectContaining({ filename, dataBase64: expect.any(String) }));

vi.mock('../../../services/projectService', () => ({
  projectService: {
    addLayer: vi.fn(),
    updateLayer: vi.fn(),
    updateCutEntry: vi.fn(),
    getProject: vi.fn().mockResolvedValue(null),
  },
}));

import { projectService } from '../../../services/projectService';
const mockedProjectService = projectService as unknown as Record<string, ReturnType<typeof vi.fn>>;

const initialState = useProjectStore.getState();
const initialArtLibraryState = useArtLibraryStore.getState();

function makeResolvedLayer(
  id: string,
  name: string,
  operation: 'line' | 'image',
  colorTag: string,
) {
  return makeLayer({
    id,
    name,
    operation,
    color_tag: colorTag,
    order_index: 1,
    power_percent: 100,
    speed_mm_min: 1000,
  });
}

afterEach(() => {
  cleanup();
  useProjectStore.setState(initialState, true);
  useArtLibraryStore.setState(initialArtLibraryState, true);
  tauriDragDrop.handler = null;
  mockImportFilePaths.mockClear();
  mockImportFileData.mockClear();
  mockPickFiles.mockReset();
  mockPickFiles.mockResolvedValue([]);
  vi.unstubAllGlobals();
  mockedProjectService.addLayer.mockClear();
  mockedProjectService.updateLayer.mockClear();
  mockedProjectService.updateCutEntry.mockClear();
});

function setProject() {
  useProjectStore.setState({
    project: makeProject({
      metadata: {
        format_version: '1',
        app_version: '0.1.0',
        project_id: 'p1',
        project_name: 'Test',
        created_at: '',
        modified_at: '',
      },
      layers: [
        makeLayer({
          id: 'l1',
          name: 'Layer 1',
          operation: 'cut',
          color_tag: '#ff0000',
          power_percent: 100,
        }),
      ],
      objects: [],
      assets: [],
    }),
    selectedLayerId: 'l1',
  });
}

function stubUnreadableFileReader() {
  class UnreadableFileReader {
    error = new DOMException('The requested file could not be read.', 'NotReadableError');
    result: string | ArrayBuffer | null = null;
    onerror: ((event: Event) => void) | null = null;
    onload: ((event: Event) => void) | null = null;

    readAsDataURL() {
      queueMicrotask(() => this.onerror?.(new Event('error')));
    }
  }

  vi.stubGlobal('FileReader', UnreadableFileReader);
}

async function emitNativeDragDropEvent(payload: { type: string; paths?: string[] }) {
  if (!tauriDragDrop.handler) {
    throw new Error('Native drag-drop handler was not registered');
  }
  await act(async () => {
    await tauriDragDrop.handler?.({ payload });
  });
}

describe('ImportDropZone', () => {
  it.each(['paths', 'data'] as const)('keeps project and selection unchanged after repeated failed %s imports', async (source) => {
    useProjectStore.setState({
      project: makeProject({ layers: [], objects: [], assets: [], dirty: false }),
      selectedLayerId: null,
      pendingPaletteColor: '#0000FF',
    });
    const before = useProjectStore.getState();
    for (let attempt = 0; attempt < 3; attempt++) {
      const failure = new Error('Unsupported PDF drawing operator');
      if (source === 'paths') {
        mockImportFilePaths.mockRejectedValueOnce(failure);
        await expect(before.importFilePaths(['/tmp/design.pdf'])).rejects.toThrow(failure);
      } else {
        mockImportFileData.mockRejectedValueOnce(failure);
        await expect(before.importFileData([{ filename: 'design.pdf', dataBase64: 'JVBERg==' }])).rejects.toThrow(failure);
      }
      const after = useProjectStore.getState();
      expect(after.project).toBe(before.project);
      expect(after.selectedLayerId).toBe(before.selectedLayerId);
      expect(after.pendingPaletteColor).toBe(before.pendingPaletteColor);
      expect(after.project?.dirty).toBe(false);
    }
    expect(mockedProjectService.addLayer).not.toHaveBeenCalled();
    expect(mockedProjectService.updateLayer).not.toHaveBeenCalled();
    expect(mockedProjectService.updateCutEntry).not.toHaveBeenCalled();
  });

  it('includes existing family settings in the atomic import request', async () => {
    setProject();
    const project = useProjectStore.getState().project!;
    Object.assign(project.layers[0].entries[0], {
      speed_mm_min: 777, power_percent: 42, power_min_percent: 5,
      air_assist: true, z_offset_mm: 2, gcode_prefix: 'M8', gcode_suffix: 'M9',
    });
    mockImportFilePaths.mockResolvedValueOnce([]);
    await useProjectStore.getState().importFilePaths(['/tmp/photo.png']);
    expect(mockImportFilePaths).toHaveBeenCalledWith(['/tmp/photo.png'], 'l1', {
      name: 'Layer 1', operation: 'image', color_tag: '#ff0000',
      entry_patch: {
        speed_mm_min: 777, power_percent: 42, power_min_percent: 5,
        air_assist: true, z_offset_mm: 2, z_step_per_pass_mm: 0, power_mode: null,
        gcode_prefix: 'M8', gcode_suffix: 'M9',
      },
    });
    expect(mockedProjectService.addLayer).not.toHaveBeenCalled();
  });

  it('clears the file overlay when a drag leaves from the nested canvas surface', () => {
    setProject();
    const { getByText, queryByText } = render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );

    const canvasSurface = getByText('content');
    const file = new File(['0\nSECTION'], 'drawing.dxf');
    const dataTransfer = { files: [file], items: [], types: ['Files'] };

    fireEvent.dragEnter(canvasSurface, { dataTransfer });
    expect(queryByText('Drop files to import')).not.toBeNull();

    fireEvent.dragLeave(canvasSurface, {
      dataTransfer,
      relatedTarget: document.body,
    });
    expect(queryByText('Drop files to import')).toBeNull();
  });

  it('shows the drop overlay on a file drag: token frame, elevated label, never catching the pointer', () => {
    setProject();
    const { getByText, getByTestId } = render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );
    const dataTransfer = { files: [new File(['<svg/>'], 'logo.svg')], items: [], types: ['Files'] };
    fireEvent.dragEnter(getByText('content'), { dataTransfer });
    const overlay = getByTestId('import-drop-overlay');
    expect(overlay.className).toContain('pointer-events-none');
    expect(overlay.className).toContain('rounded-bb-panel');
    const label = getByText('Drop files to import');
    expect(label.className).toContain('bg-bb-surface-elevated');
    expect(label.className).toContain('text-title');
    expect(label.className).not.toContain('text-bb-accent');
  });

  it('clears a late file-overlay event when an asynchronous DXF drop completes', async () => {
    setProject();
    let finishImport: ((value: Array<{ id: string }>) => void) | undefined;
    mockImportFileData.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishImport = resolve;
        }),
    );
    mockedProjectService.getProject.mockResolvedValue(useProjectStore.getState().project);

    const { container, queryByText } = render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );
    const zone = container.firstChild as HTMLElement;
    const file = new File(['0\nSECTION'], 'drawing.dxf');
    const dataTransfer = { files: [file], items: [], types: ['Files'] };

    fireEvent.dragEnter(zone, { dataTransfer });
    fireEvent.drop(zone, { dataTransfer });
    await waitFor(() => {
      expect(mockImportFileData).toHaveBeenCalledOnce();
      expect(finishImport).toBeTypeOf('function');
    });
    // Model a trailing drag-enter from the WebView while the import promise is
    // still settling. The finished drop must clear this stale visual state.
    fireEvent.dragEnter(zone, { dataTransfer });
    expect(queryByText('Drop files to import')).not.toBeNull();

    await act(async () => {
      finishImport?.([{ id: 'obj1' }]);
    });

    await waitFor(() => {
      expect(queryByText('Drop files to import')).toBeNull();
    });
  });

  it('imports supported file paths from Tauri native drag-drop events', async () => {
    setProject();
    mockImportFilePaths.mockResolvedValue([{ id: 'obj1' }]);
    mockedProjectService.getProject.mockResolvedValue(useProjectStore.getState().project);

    render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );

    await emitNativeDragDropEvent({
      type: 'drop',
      paths: ['/tmp/drawing.dxf'],
    });

    await waitFor(() => {
      expect(mockImportFilePaths).toHaveBeenCalledWith(['/tmp/drawing.dxf'], 'l1');
    });
  });

  it('imports dropped file contents for supported formats including DXF', async () => {
    setProject();
    mockImportFileData.mockResolvedValue([{ id: 'obj1' }]);
    mockedProjectService.getProject.mockResolvedValue(useProjectStore.getState().project);

    const { container } = render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );

    const zone = container.firstChild as HTMLElement;

    const dxfFile = new File(['0\nSECTION'], 'drawing.dxf');

    fireEvent.drop(zone, {
      dataTransfer: {
        files: [dxfFile],
        items: [],
        types: ['Files'],
      },
    });

    await waitFor(() => {
      expect(mockImportFileData).toHaveBeenCalledWith(dataFiles(['drawing.dxf']), 'l1');
    });
  });

  it('recovers an unreadable Windows drop through the native file picker', async () => {
    setProject();
    stubUnreadableFileReader();
    mockPickFiles.mockResolvedValueOnce(['C:\\Users\\maker\\drawing.dxf']);
    mockImportFilePaths.mockResolvedValueOnce([{ id: 'obj1', layer_id: 'l1' }]);
    mockedProjectService.getProject.mockResolvedValue(useProjectStore.getState().project);

    const { container } = render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );

    const zone = container.firstChild as HTMLElement;
    fireEvent.drop(zone, {
      dataTransfer: {
        files: [new File(['0\nSECTION'], 'drawing.dxf')],
        items: [],
        types: ['Files'],
      },
    });

    await waitFor(() => {
      expect(mockPickFiles).toHaveBeenCalledOnce();
      expect(mockImportFilePaths).toHaveBeenCalledWith(['C:\\Users\\maker\\drawing.dxf'], 'l1');
    });
    expect(mockImportFileData).not.toHaveBeenCalled();
  });

  it('allows the native recovery picker to be cancelled', async () => {
    setProject();
    stubUnreadableFileReader();
    mockPickFiles.mockResolvedValueOnce([]);

    const { container } = render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );

    const zone = container.firstChild as HTMLElement;
    fireEvent.drop(zone, {
      dataTransfer: {
        files: [new File(['x'], 'photo.png')],
        items: [],
        types: ['Files'],
      },
    });

    await waitFor(() => {
      expect(mockPickFiles).toHaveBeenCalledOnce();
    });
    expect(mockImportFilePaths).not.toHaveBeenCalled();
    expect(mockImportFileData).not.toHaveBeenCalled();
  });

  it('imports Lbrn projects dropped from the desktop', async () => {
    setProject();
    mockImportFileData.mockResolvedValue([{ id: 'obj1', layer_id: 'l1' }]);
    mockedProjectService.getProject.mockResolvedValue(useProjectStore.getState().project);

    const { container } = render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );

    const zone = container.firstChild as HTMLElement;
    const lbrnFile = new File(['<LbrnProject FormatVersion="1"/>'], 'project.lbrn2');

    fireEvent.drop(zone, {
      dataTransfer: { files: [lbrnFile], items: [], types: ['Files'] },
    });

    await waitFor(() => {
      expect(mockImportFileData).toHaveBeenCalledWith(dataFiles(['project.lbrn2']), 'l1');
      expect(useProjectStore.getState().selectedObjectIds).toEqual(['obj1']);
    });
  });

  it('does not intercept in-app art library drags as file imports', async () => {
    setProject();
    useArtLibraryStore.setState((state) => ({
      ...state,
      dragState: {
        sourceLibraryId: 'library-1',
        itemId: 'item-1',
        dropEffect: 'copy',
        dropAllowed: true,
        targetLibraryId: null,
      },
    }));

    const { container, queryByText } = render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );
    const zone = container.firstChild as HTMLElement;
    const svgFile = new File([''], 'shape.svg');
    Object.defineProperty(svgFile, 'path', { value: '/tmp/shape.svg' });

    fireEvent.dragEnter(zone, {
      dataTransfer: { files: [svgFile], items: [], types: ['Files'] },
    });
    fireEvent.drop(zone, {
      dataTransfer: { files: [svgFile], items: [], types: ['Files'] },
    });

    await waitFor(() => {
      expect(mockImportFilePaths).not.toHaveBeenCalled();
      expect(mockImportFileData).not.toHaveBeenCalled();
    });
    expect(queryByText('Drop files to import')).toBeNull();
  });

  it('does not intercept art library drags armed after the drop zone rendered', async () => {
    setProject();

    const { container, queryByText } = render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );
    const zone = container.firstChild as HTMLElement;
    const svgFile = new File([''], 'shape.svg');
    Object.defineProperty(svgFile, 'path', { value: '/tmp/shape.svg' });

    useArtLibraryStore.setState((state) => ({
      ...state,
      dragState: {
        sourceLibraryId: 'library-1',
        itemId: 'item-1',
        dropEffect: 'copy',
        dropAllowed: true,
        targetLibraryId: null,
      },
    }));

    fireEvent.dragEnter(zone, {
      dataTransfer: { files: [svgFile], items: [], types: ['Files'] },
    });
    fireEvent.drop(zone, {
      dataTransfer: { files: [svgFile], items: [], types: ['Files'] },
    });

    await waitFor(() => {
      expect(mockImportFilePaths).not.toHaveBeenCalled();
      expect(mockImportFileData).not.toHaveBeenCalled();
    });
    expect(queryByText('Drop files to import')).toBeNull();
  });

  it('ignores G-code extensions in drag-drop import', async () => {
    setProject();
    mockedProjectService.getProject.mockResolvedValue(useProjectStore.getState().project);

    const { container } = render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );

    const zone = container.firstChild as HTMLElement;
    const gcodeFile = new File([''], 'toolpath.nc');
    Object.defineProperty(gcodeFile, 'path', { value: '/tmp/toolpath.nc' });

    fireEvent.drop(zone, {
      dataTransfer: {
        files: [gcodeFile],
        items: [],
        types: ['Files'],
      },
    });

    await waitFor(() => {
      expect(mockImportFilePaths).not.toHaveBeenCalled();
      expect(mockImportFileData).not.toHaveBeenCalled();
    });
  });

  it('batches multiple supported files into one importFilePaths call', async () => {
    setProject(); // active layer l1 is cut, color #ff0000
    // Submit destination settings with the batch; the backend creates the
    // image sibling only if every file imports successfully.
    mockedProjectService.getProject.mockResolvedValue({
      ...useProjectStore.getState().project!,
      layers: [
        ...useProjectStore.getState().project!.layers,
        makeResolvedLayer('l-img', 'Layer 1', 'image', '#ff0000'),
      ],
    });
    mockImportFileData.mockResolvedValue([{ id: 'obj1', layer_id: 'l-img' }]);

    const { container } = render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );

    const zone = container.firstChild as HTMLElement;

    const files = ['a.svg', 'b.png', 'c.bmp', 'd.pdf'].map((name) => new File(['x'], name));

    fireEvent.drop(zone, {
      dataTransfer: { files, items: [], types: ['Files'] },
    });

    await waitFor(() => {
      expect(mockedProjectService.addLayer).not.toHaveBeenCalled();
      expect(mockImportFileData).toHaveBeenCalledWith(
        dataFiles(['a.svg', 'b.png', 'c.bmp', 'd.pdf']),
        'l1',
        expect.objectContaining({ name: 'Layer 1', operation: 'image', color_tag: '#ff0000' }),
      );
    });
  });

  it('routes a single raster drop through the family resolver to an image sibling', async () => {
    setProject(); // active layer l1 is cut, color #ff0000
    mockedProjectService.getProject.mockResolvedValue({
      ...useProjectStore.getState().project!,
      layers: [
        ...useProjectStore.getState().project!.layers,
        makeResolvedLayer('l-img', 'Layer 1', 'image', '#ff0000'),
      ],
    });
    mockImportFileData.mockResolvedValue([{ id: 'obj1', layer_id: 'l-img' }]);

    const { container } = render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );

    const zone = container.firstChild as HTMLElement;
    const pngFile = new File(['x'], 'photo.png');

    fireEvent.drop(zone, {
      dataTransfer: { files: [pngFile], items: [], types: ['Files'] },
    });

    await waitFor(() => {
      expect(mockedProjectService.addLayer).not.toHaveBeenCalled();
      expect(mockedProjectService.updateLayer).not.toHaveBeenCalled();
      expect(mockImportFileData).toHaveBeenCalledWith(
        dataFiles(['photo.png']),
        'l1',
        expect.objectContaining({ name: 'Layer 1', operation: 'image', color_tag: '#ff0000' }),
      );
    });

    // Final selection matches the layer id returned by the backend
    // for the imported object.
    await waitFor(() => {
      expect(useProjectStore.getState().selectedLayerId).toBe('l-img');
    });
  });

  it('ignores unsupported file extensions', async () => {
    setProject();
    const { container } = render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );

    const zone = container.firstChild as HTMLElement;

    const file = new File([''], 'readme.txt');
    Object.defineProperty(file, 'path', { value: '/tmp/readme.txt' });

    fireEvent.drop(zone, {
      dataTransfer: { files: [file], items: [], types: ['Files'] },
    });

    // Give time for async handler
    await new Promise((r) => setTimeout(r, 50));

    expect(mockImportFilePaths).not.toHaveBeenCalled();
    expect(mockImportFileData).not.toHaveBeenCalled();
  });

  it('routes raster import to new image layer when pending palette matches non-image layer', async () => {
    setProject();
    // Pending palette matches existing cut layer's color
    useProjectStore.setState({ pendingPaletteColor: '#ff0000' });

    mockedProjectService.getProject.mockResolvedValue({
      ...useProjectStore.getState().project!,
      layers: [
        ...useProjectStore.getState().project!.layers,
        makeResolvedLayer('l-img', 'Layer 1', 'image', '#ff0000'),
      ],
    });
    mockImportFileData.mockResolvedValue([{ id: 'obj1', layer_id: 'l-img' }]);

    const { container } = render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );

    const zone = container.firstChild as HTMLElement;
    const pngFile = new File(['x'], 'photo.png');

    fireEvent.drop(zone, {
      dataTransfer: { files: [pngFile], items: [], types: ['Files'] },
    });

    await waitFor(() => {
      expect(mockedProjectService.addLayer).not.toHaveBeenCalled();
      expect(mockedProjectService.updateLayer).not.toHaveBeenCalled();
      expect(mockImportFileData).toHaveBeenCalledWith(
        dataFiles(['photo.png']),
        'l1',
        expect.objectContaining({ name: 'Layer 1', operation: 'image', color_tag: '#ff0000' }),
      );
    });

    expect(useProjectStore.getState().pendingPaletteColor).toBeNull();
  });

  it('resolves pending palette color on drag-drop import', async () => {
    setProject();
    useProjectStore.setState({ pendingPaletteColor: '#0000FF' });

    mockedProjectService.getProject.mockResolvedValue({
      ...useProjectStore.getState().project!,
      layers: [
        ...useProjectStore.getState().project!.layers,
        makeResolvedLayer('l-new', 'C03', 'line', '#0000ff'),
      ],
    });
    mockImportFileData.mockResolvedValue([{ id: 'obj1', layer_id: 'l-new' }]);

    const { container } = render(
      <ImportDropZone>
        <div>content</div>
      </ImportDropZone>,
    );

    const zone = container.firstChild as HTMLElement;
    const svgFile = new File(['<svg/>'], 'shape.svg');

    fireEvent.drop(zone, {
      dataTransfer: { files: [svgFile], items: [], types: ['Files'] },
    });

    await waitFor(() => {
      expect(mockedProjectService.addLayer).not.toHaveBeenCalled();
      expect(mockedProjectService.updateLayer).not.toHaveBeenCalled();
      expect(mockImportFileData).toHaveBeenCalledWith(dataFiles(['shape.svg']), 'l1', {
        name: 'C03', operation: 'line', color_tag: '#0000ff',
      });
    });

    // Pending color should be cleared
    expect(useProjectStore.getState().pendingPaletteColor).toBeNull();
  });
});

import { describe, it, expect, vi, afterEach } from 'vitest';
import { render, screen, cleanup, fireEvent, waitFor, act, within } from '@testing-library/react';
import { PropertiesPanel } from '../PropertiesPanel';
import { useProjectStore } from '../../../stores/projectStore';
import { useUiStore } from '../../../stores/uiStore';
import { useMeasurementStore } from '../../../stores/measurementStore';
import { importService } from '../../../services/importService';
import { INSPECTOR_CARD_CLASS } from '../../shared/panelAppearance';
import { projectService } from '../../../services/projectService';
import { chooseOption, chooseOptionByValueSync, selectedOptionLabel, selectedOptionValue } from '../../../test-utils/selectHelpers';
import { makeLayer, makeProject as makeProjectFixture, makeProjectObject, makeStarObjectData, makeTextObjectData } from '../../../test-utils/projectFixtures';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn((cmd: string) => {
    if (cmd === 'get_system_fonts') {
      return Promise.resolve(['Arial', 'Noto Sans CJK SC']);
    }
    return Promise.resolve(null);
  }),
}));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const makeProject = (objectOverrides: Record<string, unknown> = {}, transformOverrides: Record<string, unknown> = {}) => ({
  ...makeProjectFixture({
    metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p1', project_name: 'Test', created_at: '', modified_at: '' },
    layers: [makeLayer({ id: 'l1', name: 'L1', operation: 'line', color_tag: '#ff0000' })],
    assets: [],
  }),
  objects: [makeProjectObject({
    id: 'obj1',
    name: 'Rect1',
    transform: { a: 1, b: 0, c: 0, d: 1, tx: 0, ty: 0, ...transformOverrides },
    bounds: { min: { x: 10, y: 20 }, max: { x: 60, y: 70 } },
    layer_id: 'l1',
    data: { type: 'shape' as const, kind: 'rectangle' as const, width: 50, height: 50, corner_radius: 5 },
    ...objectOverrides,
  })],
});

const initialState = useProjectStore.getState();
const initialUiState = useUiStore.getState();

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useProjectStore.setState(initialState, true);
  useUiStore.setState(initialUiState, true);
  useMeasurementStore.getState().clear();
  useMeasurementStore.setState({ mode: 'linear' });
});

describe('PropertiesPanel', () => {
  it('keeps the chosen reference point after deselecting and importing another object', async () => {
    const project = makeProject();
    project.workspace.origin = 'bottom_left';
    project.workspace.bed_height_mm = 300;
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'], selectedLayerId: 'l1' });
    render(<PropertiesPanel />);

    fireEvent.click(screen.getByRole('radio', { name: 'Bottom left' }));
    expect(screen.getAllByRole('spinbutton')[1]).toHaveProperty('value', '230');

    act(() => useProjectStore.getState().selectObjects([]));
    expect(screen.queryByRole('radio', { name: 'Bottom left' })).toBeNull();

    const importedObject = makeProjectObject({
      id: 'imported', layer_id: 'l1',
      bounds: { min: { x: 100, y: 50 }, max: { x: 140, y: 80 } },
    });
    vi.spyOn(importService, 'importFilePaths').mockResolvedValue([importedObject]);
    vi.spyOn(projectService, 'getProject').mockResolvedValue({
      ...project, objects: [...project.objects, importedObject],
    });
    vi.spyOn(projectService, 'getUndoState').mockResolvedValue({ can_undo: false, can_redo: false });

    await act(async () => {
      await useProjectStore.getState().importFilePaths(['/tmp/medal.lbrn2'], 'l1');
    });

    expect(useProjectStore.getState().selectedObjectIds).toEqual(['imported']);
    expect(screen.getByRole('radio', { name: 'Bottom left' }).getAttribute('aria-checked')).toBe('true');
    expect(screen.getAllByRole('spinbutton')[0]).toHaveProperty('value', '100');
    expect(screen.getAllByRole('spinbutton')[1]).toHaveProperty('value', '220');
  });

  it('shows contextual Measure modes even when nothing is selected', () => {
    useProjectStore.setState({ project: makeProjectFixture({ objects: [] }), selectedObjectIds: [] });
    useUiStore.setState({ activeTool: 'measure' });

    render(<PropertiesPanel />);

    expect(screen.getByTestId('measurement-properties-section')).toBeDefined();
    expect(screen.getByRole('radio', { name: 'Linear' }).getAttribute('aria-checked')).toBe('true');
    fireEvent.click(screen.getByRole('radio', { name: 'Gap' }));
    expect(useMeasurementStore.getState().mode).toBe('gap');
    expect(screen.getByText('Click two objects to measure their closest gap')).toBeDefined();
  });

  it('shows persistent measurement results and clears them from Properties', () => {
    useProjectStore.setState({ project: makeProjectFixture({ objects: [] }), selectedObjectIds: [] });
    useUiStore.setState({ activeTool: 'measure' });
    useMeasurementStore.getState().setResult({
      kind: 'linear',
      start: { x: 0, y: 0 },
      end: { x: 30, y: 40 },
      dxMm: 30,
      dyMm: 40,
      lengthMm: 50,
      angleDeg: 53.13,
    });

    render(<PropertiesPanel />);

    expect(screen.getByTestId('measurement-results').textContent).toContain('50.00 mm');
    fireEvent.click(screen.getByRole('button', { name: 'Clear measurement' }));
    expect(useMeasurementStore.getState().result).toBeNull();
  });

  it('shows one Warp tool with 4-point and 16-point modes in Properties', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    useUiStore.setState({ activeTool: 'warp', meshDeformMode: 'warp' });

    render(<PropertiesPanel />);

    const section = screen.getByTestId('warp-properties-section');
    const fourPoint = screen.getByRole('radio', { name: 'Warp Selection (4 Points)' });
    const sixteenPoint = screen.getByRole('radio', { name: 'Deform Selection (16 Points)' });
    expect(fourPoint.getAttribute('aria-checked')).toBe('true');
    expect(screen.getByTestId('properties-power-scale-slider').compareDocumentPosition(section) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    fireEvent.click(sixteenPoint);
    expect(useUiStore.getState().activeTool).toBe('warp');
    expect(useUiStore.getState().meshDeformMode).toBe('mesh');
    expect(sixteenPoint.getAttribute('aria-checked')).toBe('true');
  });

  it('shows NodeCraft-style node modes in Properties instead of a canvas-side toolbar', () => {
    useProjectStore.setState({ project: makeProjectFixture({ objects: [] }), selectedObjectIds: [] });
    useUiStore.setState({ activeTool: 'node', nodeSubMode: 'select' });

    render(<PropertiesPanel />);

    const section = screen.getByTestId('node-editing-section');
    const modeLabels = [
      'Select / Move (Esc)',
      'Insert Node (I)',
      'Insert Midpoint (M)',
      'Break at Node (B)',
      'Delete Node (D)',
      'Delete Segment (X)',
      'Convert to Line (L)',
      'Convert to Smooth (S)',
      'Convert to Corner (C)',
      'Extend to Intersection (E)',
    ];
    modeLabels.forEach((label) => {
      const button = screen.getByRole('button', { name: label });
      expect(button.querySelector('svg')).not.toBeNull();
    });
    // A plain named group: each mode is its own tab stop, so it is not a toolbar (final fix M4).
    const modes = within(section).getByRole('group', { name: 'Node Edit' });
    expect(modes.querySelectorAll(':scope > div').length).toBe(5);
    expect(section.querySelector('[role="toolbar"]')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Align to Angle (A)' })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Insert Midpoint (M)' }));
    expect(useUiStore.getState().nodeSubMode).toBe('insert_midpoint');
    expect(screen.getByRole('button', { name: 'Insert Midpoint (M)' }).getAttribute('aria-pressed')).toBe('true');

    fireEvent.click(screen.getByRole('button', { name: 'Node Edit' }));
    expect(screen.queryByRole('button', { name: 'Insert Node (I)' })).toBeNull();
  });

  it('places node editing after the selected object properties', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    useUiStore.setState({ activeTool: 'node', nodeSubMode: 'select' });

    render(<PropertiesPanel />);

    const powerSlider = screen.getByTestId('properties-power-scale-slider');
    const nodeEditing = screen.getByTestId('node-editing-section');
    expect(powerSlider.compareDocumentPosition(nodeEditing) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it.each([
    ['offset', 'offset-properties-section'],
    ['grid_array', 'grid-array-properties-section'],
    ['circular_array', 'circular-array-properties-section'],
  ] as const)('places the %s controls at the bottom of Properties', (kind, testId) => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    useUiStore.setState({
      activeTool: 'select',
      modifierPropertiesSession: { kind, objectIds: ['obj1'] },
    });

    render(<PropertiesPanel />);

    const powerSlider = screen.getByTestId('properties-power-scale-slider');
    const modifierSection = screen.getByTestId(testId);
    expect(powerSlider.compareDocumentPosition(modifierSection) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('places Radius controls at the bottom while the canvas tool is active', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    useUiStore.setState({ activeTool: 'radius', radiusToolValue: 7.5 });

    render(<PropertiesPanel />);

    const powerSlider = screen.getByTestId('properties-power-scale-slider');
    const radiusSection = screen.getByTestId('radius-properties-section');
    expect(powerSlider.compareDocumentPosition(radiusSection) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.queryByText('Click corner to apply radius fillet')).toBeNull();
    fireEvent.click(within(radiusSection).getByRole('button', { name: 'Help' }));
    expect(screen.getByText('Click corner to apply radius fillet')).toBeDefined();
  });

  it('shows tab width and clears placed tabs from the contextual tool section', async () => {
    const updateCutEntry = vi.fn().mockResolvedValue(true);
    const clearTabs = vi.fn().mockResolvedValue(undefined);
    const project = makeProject({
      tabs: [
        { subpath_index: 0, position: 0.2 },
        { subpath_index: 0, position: 0.7 },
      ],
    });
    useProjectStore.setState({
      project,
      selectedObjectIds: ['obj1'],
      updateCutEntry,
      clearTabs,
    });
    useUiStore.setState({ activeTool: 'tabs' });

    render(<PropertiesPanel />);

    const section = screen.getByTestId('tab-properties-section');
    expect(section.textContent).toContain('Tabs: 2');
    const widthInput = section.querySelector('input[type="number"]') as HTMLInputElement;
    expect(widthInput.value).toBe('3');
    fireEvent.change(widthInput, { target: { value: '4.5' } });
    fireEvent.blur(widthInput);
    expect(updateCutEntry).toHaveBeenCalledWith(
      'l1',
      project.layers[0].entries[0].id,
      expect.objectContaining({
        vector_settings: expect.objectContaining({ tab_width_mm: 4.5 }),
      }),
    );

    fireEvent.click(screen.getByRole('button', { name: 'Clear' }));
    await waitFor(() => expect(clearTabs).toHaveBeenCalledWith('obj1'));
  });

  it('enables Close Path only for an editable open vector and dispatches the one-shot action', () => {
    const project = makeProject({
      data: { type: 'vector_path' as const, path_data: 'M0 0L10 10', closed: false },
    });
    const immediateAction = vi.fn();
    window.addEventListener('bb:node-immediate-action', immediateAction);
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });
    useUiStore.setState({ activeTool: 'node', nodeEditOpenPathObjectId: 'obj1' });

    render(<PropertiesPanel />);

    const closePath = screen.getByRole('button', { name: 'Close Path' }) as HTMLButtonElement;
    expect(closePath.disabled).toBe(false);
    fireEvent.click(closePath);
    expect(immediateAction).toHaveBeenCalledOnce();
    expect((immediateAction.mock.calls[0][0] as CustomEvent).detail).toBe('close_open');

    window.removeEventListener('bb:node-immediate-action', immediateAction);
  });

  it('uses loaded subpath state instead of the coarse object closed flag', () => {
    const project = makeProject({
      data: { type: 'vector_path' as const, path_data: 'M0 0L10 0Z M20 0L30 10', closed: true },
    });
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });
    useUiStore.setState({ activeTool: 'node', nodeEditOpenPathObjectId: 'obj1' });

    render(<PropertiesPanel />);

    expect((screen.getByRole('button', { name: 'Close Path' }) as HTMLButtonElement).disabled).toBe(false);
  });

  it('shows next-text settings when the text tool is active without a selection', () => {
    useProjectStore.setState({ project: makeProjectFixture({ objects: [] }), selectedObjectIds: [] });
    useUiStore.setState({ activeTool: 'text' });

    render(<PropertiesPanel />);

    expect(screen.getByTestId('text-defaults-card')).toBeDefined();
    expect(screen.getByText('Choose Point to click and type, or Box to drag a wrapping region.')).toBeDefined();
    expect(screen.getByRole('radio', { name: 'Point' }).getAttribute('aria-checked')).toBe('true');
  });

  it('renders corner radius field for rectangle shapes', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    render(<PropertiesPanel />);
    expect(screen.getByText('Corner Radius')).toBeDefined();
    const inputs = screen.getAllByRole('spinbutton');
    // Find the corner radius input (last spinbutton, value=5)
    const cornerRadiusInput = inputs.find((input) => (input as HTMLInputElement).value === '5');
    expect(cornerRadiusInput).toBeDefined();
  });

  it('does not edit the shape settings of a locked object', () => {
    useProjectStore.setState({ project: makeProject({ locked: true }), selectedObjectIds: ['obj1'] });
    render(<PropertiesPanel />);
    const radius = screen.getAllByRole('spinbutton').find((input) => (input as HTMLInputElement).value === '5');
    expect(radius?.matches(':disabled')).toBe(true);
    expect(screen.getByRole('button', { name: 'Convert to Path' }).matches(':disabled')).toBe(true);
  });

  it('hides corner radius field for non-rectangle objects', () => {
    const project = makeProject({
      data: { type: 'vector_path' as const, path_data: 'M0 0L10 10', closed: false },
    });
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });
    render(<PropertiesPanel />);
    expect(screen.queryByText('Corner Radius')).toBeNull();
  });

  it('does not show misleading placeholder message', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    render(<PropertiesPanel />);
    expect(screen.queryByText(/Position and numeric edits/)).toBeNull();
  });

  it('keeps the object lock control out of the property list', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    render(<PropertiesPanel />);
    expect(screen.queryByText('Locked')).toBeNull();
  });

  it('uses the shared inspector card and power slider', async () => {
    const updateObject = vi.fn();
    useProjectStore.setState({
      project: makeProject({ power_scale: 0.5 }),
      selectedObjectIds: ['obj1'],
      updateObject,
    });

    render(<PropertiesPanel />);

    expect(screen.getByTestId('properties-card').className).toBe(INSPECTOR_CARD_CLASS);
    expect(screen.getByTestId('object-visibility-help').textContent).toContain('excluded from the job');
    expect(screen.getByText(/Multiplies this object/)).toBeDefined();
    expect(screen.getByText(/Lower values run earlier/)).toBeDefined();
    const powerSlider = screen.getByTestId('properties-power-scale-slider') as HTMLInputElement;
    expect(powerSlider.type).toBe('range');
    expect(powerSlider.value).toBe('50');

    fireEvent.change(powerSlider, { target: { value: '65' } });
    await act(async () => { fireEvent.pointerUp(powerSlider); });
    expect(updateObject).toHaveBeenCalledWith('obj1', { power_scale: 0.65 });
  });

  it('a Power Scale drag moves the slider live but is one change', async () => {
    const updateObject = vi.fn();
    useProjectStore.setState({
      project: makeProject({ power_scale: 0.5 }),
      selectedObjectIds: ['obj1'],
      updateObject,
    });
    render(<PropertiesPanel />);
    const slider = screen.getByTestId('properties-power-scale-slider') as HTMLInputElement;

    for (const value of ['55', '60', '72']) {
      fireEvent.change(slider, { target: { value } });
      expect(slider.value).toBe(value);
    }
    expect(updateObject).not.toHaveBeenCalled();

    await act(async () => { fireEvent.pointerUp(slider); });
    expect(updateObject.mock.calls).toEqual([['obj1', { power_scale: 0.72 }]]);
  });

  it('Power Scale follows the object when Undo or a new selection changes it', async () => {
    useProjectStore.setState({
      project: makeProject({ power_scale: 0.5 }),
      selectedObjectIds: ['obj1'],
      updateObject: vi.fn(),
    });
    render(<PropertiesPanel />);
    const slider = () => screen.getByTestId('properties-power-scale-slider') as HTMLInputElement;
    fireEvent.change(slider(), { target: { value: '72' } });
    await act(async () => { fireEvent.pointerUp(slider()); });

    act(() => useProjectStore.setState({ project: makeProject({ power_scale: 0.72 }) }));
    expect(slider().value).toBe('72');
    act(() => useProjectStore.setState({ project: makeProject({ power_scale: 0.5 }) }));
    expect(slider().value).toBe('50');
  });

  it('renders Sides input for polygon objects', () => {
    const project = makeProject({
      data: { type: 'polygon' as const, sides: 6, radius: 25 },
    });
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });
    render(<PropertiesPanel />);
    expect(screen.getByText('Sides')).toBeDefined();
    const inputs = screen.getAllByRole('spinbutton');
    const sidesInput = inputs.find((input) => (input as HTMLInputElement).value === '6');
    expect(sidesInput).toBeDefined();
  });

  it('renders Points/Bulge/Ratio for star objects', () => {
    const project = makeProject({
      data: makeStarObjectData(),
    });
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });
    render(<PropertiesPanel />);
    expect(screen.getByText('Points')).toBeDefined();
    expect(screen.getByText('Bulge')).toBeDefined();
    expect(screen.getByText('Ratio')).toBeDefined();
    expect(screen.getByText('Dual Radius')).toBeDefined();
  });

  it('hides star fields for non-star objects', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    render(<PropertiesPanel />);
    expect(screen.queryByText('Points')).toBeNull();
    expect(screen.queryByText('Bulge')).toBeNull();
  });

  it('shows Ratio 2 when dual_radius is enabled', () => {
    const project = makeProject({
      data: makeStarObjectData({ dual_radius: true, ratio2: 0.7 }),
    });
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });
    render(<PropertiesPanel />);
    expect(screen.getByText('Ratio 2')).toBeDefined();
  });

  it('renders text shape properties and mode-specific visibility', async () => {
    const project = makeProject({
      data: {
        type: 'text' as const,
        content: 'Hello',
        font_family: 'sans-serif',
        font_size_mm: 10,
        alignment: 'left' as const,
        alignment_v: 'top' as const,
        bold: false,
        italic: false,
        upper_case: false,
        welded: false,
        h_spacing: 0,
        v_spacing: 0,
        on_path: false,
        path_offset: 0,
        distort: false,
        layout_mode: 'straight' as const,
        rtl: false,
        bend_radius: 0,
        transform_style: 'none' as const,
        transform_curve: 0,
        circle_placement: 'top_outside' as const,
        max_width: 40,
        squeeze: true,
        ignore_empty_vars: true,
      },
    });
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });
    render(<PropertiesPanel />);
    expect(screen.getByText(/Box width/)).toBeDefined();
    expect(screen.getByText('Squeeze to fit')).toBeDefined();
    expect(screen.queryByText('Ignore Empty Vars')).toBeNull();
    expect(screen.getByText('RTL')).toBeDefined();
    expect(screen.queryByText('Path Offset')).toBeNull();
    expect(screen.queryByText('Bend Radius')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Font: sans-serif' }));
    expect(await screen.findByRole('option', { name: 'Noto Sans CJK SC' })).toBeDefined();
  });

  it('keeps the shared object flow before text-specific controls', () => {
    const project = makeProject({ data: makeTextObjectData({ content: 'Hello' }) });
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });

    render(<PropertiesPanel />);

    const textPanel = screen.getByTestId('text-properties-panel');
    const transformPanel = screen.getByTestId('transform-section');
    const powerSlider = screen.getByTestId('properties-power-scale-slider');
    expect(transformPanel.compareDocumentPosition(powerSlider) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(powerSlider.compareDocumentPosition(textPanel) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('loads system fonts in the text properties panel', async () => {
    const project = makeProject({
      data: makeTextObjectData({ font_family: 'Arial' }),
    });
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });

    render(<PropertiesPanel />);

    fireEvent.click(screen.getByRole('button', { name: /^Font:/ }));
    expect(await screen.findByRole('option', { name: 'Noto Sans CJK SC' })).toBeDefined();
  });

  it('shows missing glyph warnings for text objects', async () => {
    const project = makeProject({
      data: makeTextObjectData({ missing_glyphs: ['中'] }),
    });
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });

    render(<PropertiesPanel />);

    expect(screen.getByText(/Missing glyphs: 中/)).toBeDefined();
    fireEvent.click(screen.getByRole('button', { name: /^Font:/ }));
    expect(await screen.findByRole('option', { name: 'Noto Sans CJK SC' })).toBeDefined();
  });

  it('does not duplicate the Transform section width and height controls', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });

    render(<PropertiesPanel />);

    expect(screen.queryByLabelText('Width')).toBeNull();
    expect(screen.queryByLabelText('Height')).toBeNull();
  });

  it('Path layout enters guide-pick mode from the text properties panel', async () => {
    const project = makeProject({
      data: {
        type: 'text' as const,
        content: 'Hello',
        font_family: 'sans-serif',
        font_size_mm: 10,
        alignment: 'left' as const,
        alignment_v: 'top' as const,
        bold: false,
        italic: false,
        upper_case: false,
        welded: false,
        h_spacing: 0,
        v_spacing: 0,
        on_path: false,
        path_offset: 0,
        distort: false,
        layout_mode: 'straight' as const,
        rtl: false,
        bend_radius: 0,
        transform_style: 'none' as const,
        transform_curve: 0,
        circle_placement: 'top_outside' as const,
        max_width: null,
        squeeze: false,
        ignore_empty_vars: false,
      },
    });
    const updateObjectData = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'], updateObjectData });
    useUiStore.setState({ pendingGuidePathTextId: null });

    render(<PropertiesPanel />);
    await chooseOption('Shape', 'Path');

    await waitFor(() => {
      expect(updateObjectData).toHaveBeenCalledWith(
        'obj1',
        expect.objectContaining({ layout_mode: 'path', on_path: true }),
      );
    });
    expect(useUiStore.getState().pendingGuidePathTextId).toBe('obj1');
  });

  it('Convert to Path reloads with preview invalidation', async () => {
    const loadProjectSpy = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeProject(),
      selectedObjectIds: ['obj1'],
      loadProject: loadProjectSpy,
    });

    render(<PropertiesPanel />);

    fireEvent.click(screen.getByRole('button', { name: 'Convert to Path' }));

    await waitFor(() => {
      expect(loadProjectSpy).toHaveBeenCalledWith({ invalidatePreview: true });
    });
  });

  it('moves only the selected objects when their layer is changed', () => {
    const base = makeProject();
    const reassignLayer = vi.fn().mockResolvedValue(true);
    const project = {
      ...base,
      layers: [
        ...base.layers,
        makeLayer({
          id: 'l2',
          name: 'L2',
          operation: 'cut',
          order_index: 1,
          color_tag: '#00ff00',
          speed_mm_min: 900,
          power_percent: 60,
        }),
      ],
      objects: [
        base.objects[0],
        { ...base.objects[0], id: 'obj2', name: 'Rect2' },
      ],
    };
    useProjectStore.setState({
      project,
      selectedObjectIds: ['obj1'],
      reassignLayer,
    });

    render(<PropertiesPanel />);
    // Task 8: the Layer control is the shared Select (was a native select).
    chooseOptionByValueSync('Layer', 'l2');

    expect(reassignLayer).toHaveBeenCalledWith(['obj1'], 'l2');
  });

  it('shows Mixed for a multi-layer selection and moves the full selection together', () => {
    const base = makeProject();
    const reassignLayer = vi.fn().mockResolvedValue(true);
    const project = {
      ...base,
      layers: [
        ...base.layers,
        makeLayer({
          id: 'l2',
          name: 'L2',
          operation: 'cut',
          order_index: 1,
          color_tag: '#00ff00',
        }),
        makeLayer({
          id: 'l3',
          name: 'L3',
          operation: 'score',
          order_index: 2,
          color_tag: '#0000ff',
        }),
      ],
      objects: [
        base.objects[0],
        { ...base.objects[0], id: 'obj2', name: 'Rect2', layer_id: 'l2' },
      ],
    };
    useProjectStore.setState({
      project,
      selectedObjectIds: ['obj1', 'obj2'],
      reassignLayer,
    });

    render(<PropertiesPanel />);
    expect(selectedOptionLabel('Layer')).toBe('Mixed');
    expect(selectedOptionValue('Layer')).toBe('__mixed_layer__');

    chooseOptionByValueSync('Layer', 'l3');
    expect(reassignLayer).toHaveBeenCalledWith(['obj1', 'obj2'], 'l3');
  });

  it('routes multi-select visibility through the batch store action', () => {
    const base = makeProject();
    const project = {
      ...base,
      objects: [
        base.objects[0],
        { ...base.objects[0], id: 'obj2', name: 'Rect2', locked: true, visible: false },
      ],
    };
    const setObjectsVisible = vi.fn();
    useProjectStore.setState({
      project,
      selectedObjectIds: ['obj1', 'obj2'],
      setObjectsVisible,
    });

    render(<PropertiesPanel />);
    fireEvent.click(screen.getByTestId('batch-visible'));

    expect(setObjectsVisible).toHaveBeenCalledWith(['obj1', 'obj2'], true);
    expect(screen.queryByTestId('batch-locked')).toBeNull();
  });

  it('exposes object visibility without adding an object output control', () => {
    const setObjectsVisible = vi.fn();
    useProjectStore.setState({
      project: makeProject(),
      selectedObjectIds: ['obj1'],
      setObjectsVisible,
    });

    render(<PropertiesPanel />);
    const showToggle = screen.getByTestId('object-show-toggle');

    // Task 8: Show is a switch (was an eye toggle button with aria-pressed).
    expect(showToggle.getAttribute('role')).toBe('switch');
    expect(showToggle.getAttribute('aria-checked')).toBe('true');
    expect(screen.queryByText('Output')).toBeNull();

    fireEvent.click(showToggle);
    expect(setObjectsVisible).toHaveBeenCalledWith(['obj1'], false);
  });

  it('shows Group and Align actions for a multi-selection', () => {
    const base = makeProject();
    const project = {
      ...base,
      objects: [
        base.objects[0],
        { ...base.objects[0], id: 'obj2', name: 'Rect2' },
      ],
    };
    const groupObjects = vi.fn().mockResolvedValue(undefined);
    const alignObjects = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project,
      selectedObjectIds: ['obj1', 'obj2'],
      groupObjects,
      alignObjects,
    });

    render(<PropertiesPanel />);
    const groupButton = screen.getByRole('button', { name: 'Group' });
    const ungroupButton = screen.getByRole('button', { name: 'Ungroup' });
    expect(groupButton.textContent).toBe('');
    expect(ungroupButton.textContent).toBe('');
    expect(groupButton.querySelector('svg')).not.toBeNull();
    expect((ungroupButton as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(groupButton);
    fireEvent.click(screen.getByRole('button', { name: 'Align Left' }));

    expect(groupObjects).toHaveBeenCalledWith(['obj1', 'obj2']);
    expect(alignObjects).toHaveBeenCalledWith(['obj1', 'obj2'], 'left');
  });

  it('the batch Visible checkbox is mixed when only some objects are visible', () => {
    const base = makeProject();
    useProjectStore.setState({
      project: { ...base, objects: [base.objects[0], { ...base.objects[0], id: 'obj2', name: 'Rect2', visible: false }] },
      selectedObjectIds: ['obj1', 'obj2'],
    });
    render(<PropertiesPanel />);
    const visible = screen.getByRole('checkbox', { name: 'Visible' }) as HTMLInputElement;
    expect(visible).toBe(screen.getByTestId('batch-visible'));
    expect(visible.checked).toBe(false);
    expect(visible.indeterminate).toBe(true);
  });

  it('routes every align and distribute button to its action and shows the command shortcut', () => {
    const base = makeProject();
    const project = {
      ...base,
      objects: ['obj1', 'obj2', 'obj3'].map((id) => ({ ...base.objects[0], id })),
    };
    const alignObjects = vi.fn().mockResolvedValue(undefined);
    const distributeObjects = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project, selectedObjectIds: ['obj1', 'obj2', 'obj3'], alignObjects, distributeObjects });

    render(<PropertiesPanel />);
    const aligns: Array<[string, string]> = [
      ['Align Left', 'left'],
      ['Align Right', 'right'],
      ['Align Top', 'top'],
      ['Align Bottom', 'bottom'],
      ['Align Vertical Centers', 'centers_v'],
      ['Align Horizontal Centers', 'centers_h'],
    ];
    for (const [name, type] of aligns) {
      fireEvent.click(screen.getByRole('button', { name }));
      expect(alignObjects).toHaveBeenLastCalledWith(['obj1', 'obj2', 'obj3'], type);
    }
    fireEvent.click(screen.getByRole('button', { name: 'Distribute H-Centered' }));
    expect(distributeObjects).toHaveBeenLastCalledWith(['obj1', 'obj2', 'obj3'], 'h_centered');
    fireEvent.click(screen.getByRole('button', { name: 'Distribute V-Centered' }));
    expect(distributeObjects).toHaveBeenLastCalledWith(['obj1', 'obj2', 'obj3'], 'v_centered');

    // Buttons with a command show its shortcut in the tooltip.
    fireEvent.focus(screen.getByRole('button', { name: 'Group' }));
    expect(screen.getByRole('tooltip').textContent).toMatch(/^Group.+G/);
  });

  it('locked objects disable Group and every align button, and hide Distribute', () => {
    const base = makeProject();
    const project = {
      ...base,
      objects: ['obj1', 'obj2', 'obj3'].map((id) => ({ ...base.objects[0], id, locked: id === 'obj2' })),
    };
    useProjectStore.setState({ project, selectedObjectIds: ['obj1', 'obj2', 'obj3'] });
    render(<PropertiesPanel />);
    expect((screen.getByRole('button', { name: 'Group' }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole('button', { name: 'Align Left' }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.queryByRole('button', { name: 'Distribute H-Centered' })).toBeNull();
  });

  it('Dual Radius is the shared Toggle and writes the same patch', () => {
    const updateObjectData = vi.fn();
    const star = makeStarObjectData({ dual_radius: false, ratio2: null });
    useProjectStore.setState({ project: makeProject({ data: star }), selectedObjectIds: ['obj1'], updateObjectData });
    render(<PropertiesPanel />);
    fireEvent.click(screen.getByRole('checkbox', { name: 'Dual Radius' }));
    expect(updateObjectData).toHaveBeenCalledWith('obj1', { ...star, dual_radius: true, ratio2: 0.7, corner_radii: [] });
  });

  it('nothing selected shows the empty state', () => {
    useProjectStore.setState({ project: makeProjectFixture({ objects: [] }), selectedObjectIds: [] });
    render(<PropertiesPanel />);
    const empty = screen.getByText('Select an object to edit its properties');
    expect(empty.tagName).toBe('STRONG');
    expect(empty.parentElement?.className).toContain('border-dashed');
  });

  it('shows the complete icon-based Boolean operation set and routes each action', () => {
    const base = makeProject();
    const project = {
      ...base,
      objects: [
        base.objects[0],
        { ...base.objects[0], id: 'obj2', name: 'Rect2' },
      ],
    };
    const booleanWeld = vi.fn().mockResolvedValue(undefined);
    const booleanUnion = vi.fn().mockResolvedValue(undefined);
    const booleanSubtract = vi.fn().mockResolvedValue(undefined);
    const booleanIntersection = vi.fn().mockResolvedValue(undefined);
    const booleanExclude = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project,
      selectedObjectIds: ['obj1', 'obj2'],
      booleanWeld,
      booleanUnion,
      booleanSubtract,
      booleanIntersection,
      booleanExclude,
    });

    render(<PropertiesPanel />);

    const operationNames = ['Union', 'Subtract A − (B…)', 'Subtract B − (A…)', 'Intersect', 'Exclude'];
    operationNames.forEach((name) => {
      const button = screen.getByRole('button', { name });
      expect(button.className).toContain('w-9');
      expect(button.querySelector('svg')).not.toBeNull();
      fireEvent.click(button);
    });

    expect(booleanWeld).not.toHaveBeenCalled();
    expect(booleanUnion).toHaveBeenCalledWith('obj1', 'obj2');
    expect(booleanSubtract).toHaveBeenNthCalledWith(1, 'obj1', 'obj2');
    expect(booleanSubtract).toHaveBeenNthCalledWith(2, 'obj2', 'obj1');
    expect(booleanIntersection).toHaveBeenCalledWith('obj1', 'obj2');
    expect(booleanExclude).toHaveBeenCalledWith('obj1', 'obj2');
  });

  it('supports all boolean operations for three or more selected tool-layer shapes', () => {
    const base = makeProject();
    const toolLayer = makeLayer({
      id: 'tool',
      name: 'T1',
      operation: 'tool',
      color_tag: '#DA0B3F',
      is_tool_layer: true,
    });
    const objects = ['obj1', 'obj2', 'obj3'].map((id, index) => makeProjectObject({
      ...base.objects[0],
      id,
      name: `Circle ${index + 1}`,
      layer_id: toolLayer.id,
    }));
    const booleanUnionMany = vi.fn().mockResolvedValue(undefined);
    const booleanSubtractMany = vi.fn().mockResolvedValue(undefined);
    const booleanIntersectionMany = vi.fn().mockResolvedValue(undefined);
    const booleanExcludeMany = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: { ...base, layers: [toolLayer], objects },
      selectedObjectIds: objects.map((object) => object.id),
      booleanUnionMany,
      booleanSubtractMany,
      booleanIntersectionMany,
      booleanExcludeMany,
    });

    render(<PropertiesPanel />);

    fireEvent.click(screen.getByRole('button', { name: 'Union' }));
    fireEvent.click(screen.getByRole('button', { name: 'Subtract A − (B…)' }));
    fireEvent.click(screen.getByRole('button', { name: 'Subtract B − (A…)' }));
    fireEvent.click(screen.getByRole('button', { name: 'Intersect' }));
    fireEvent.click(screen.getByRole('button', { name: 'Exclude' }));

    expect(booleanUnionMany).toHaveBeenCalledWith(['obj1', 'obj2', 'obj3']);
    expect(booleanSubtractMany).toHaveBeenNthCalledWith(1, ['obj1', 'obj2', 'obj3']);
    expect(booleanSubtractMany).toHaveBeenNthCalledWith(2, ['obj3', 'obj1', 'obj2']);
    expect(booleanIntersectionMany).toHaveBeenCalledWith(['obj1', 'obj2', 'obj3']);
    expect(booleanExcludeMany).toHaveBeenCalledWith(['obj1', 'obj2', 'obj3']);
  });

  it('offers inside and outside masks for an image selected with a closed shape', () => {
    const base = makeProject();
    const image = makeProjectObject({
      id: 'image1',
      name: 'Image',
      layer_id: 'l1',
      data: {
        type: 'raster_image' as const,
        asset_key: 'asset1',
        original_width_px: 100,
        original_height_px: 100,
        masks: [],
      },
    });
    const assignImageMask = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: { ...base, objects: [image, base.objects[0]] },
      selectedObjectIds: ['image1', 'obj1'],
      assignImageMask,
    });

    render(<PropertiesPanel />);

    expect(screen.getByTestId('image-mask-section')).toBeDefined();
    expect(screen.queryByText('Boolean Operations')).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Keep Inside' }));
    fireEvent.click(screen.getByRole('button', { name: 'Keep Outside' }));

    expect(assignImageMask).toHaveBeenNthCalledWith(1, 'image1', ['obj1'], 'keep_inside');
    expect(assignImageMask).toHaveBeenNthCalledWith(2, 'image1', ['obj1'], 'keep_outside');
  });

  it('explains why an open path cannot be used as an image mask', () => {
    const base = makeProject({
      data: { type: 'vector_path' as const, path_data: 'M0 0L10 10', closed: false },
    });
    const image = makeProjectObject({
      id: 'image1',
      name: 'Image',
      layer_id: 'l1',
      data: {
        type: 'raster_image' as const,
        asset_key: 'asset1',
        original_width_px: 100,
        original_height_px: 100,
        masks: [],
      },
    });
    useProjectStore.setState({
      project: { ...base, objects: [image, base.objects[0]] },
      selectedObjectIds: ['image1', 'obj1'],
    });

    render(<PropertiesPanel />);

    expect(screen.getByText('Image masks require closed vector shapes')).toBeDefined();
    expect((screen.getByRole('button', { name: 'Keep Inside' }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole('button', { name: 'Keep Outside' }) as HTMLButtonElement).disabled).toBe(true);
  });

  it('only shows Distribute actions when at least three objects are selected', () => {
    const base = makeProject();
    const project = {
      ...base,
      objects: [
        base.objects[0],
        { ...base.objects[0], id: 'obj2', name: 'Rect2' },
        { ...base.objects[0], id: 'obj3', name: 'Rect3' },
      ],
    };
    const distributeObjects = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project,
      selectedObjectIds: ['obj1', 'obj2', 'obj3'],
      distributeObjects,
    });

    render(<PropertiesPanel />);
    fireEvent.click(screen.getByRole('button', { name: 'Distribute H-Centered' }));

    expect(distributeObjects).toHaveBeenCalledWith(['obj1', 'obj2', 'obj3'], 'h_centered');
  });

  it('shows Ungroup when a group object is selected', () => {
    const project = makeProject({
      data: { type: 'group' as const, children: ['child-a', 'child-b'] },
    });
    const ungroupObjects = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project,
      selectedObjectIds: ['obj1'],
      ungroupObjects,
    });

    render(<PropertiesPanel />);
    const groupButton = screen.getByRole('button', { name: 'Group' }) as HTMLButtonElement;
    const ungroupButton = screen.getByRole('button', { name: 'Ungroup' }) as HTMLButtonElement;
    expect(groupButton.disabled).toBe(true);
    expect(ungroupButton.disabled).toBe(false);
    fireEvent.click(ungroupButton);

    expect(ungroupObjects).toHaveBeenCalledWith('obj1');
  });

  it('shows Break Apart as a compact action for a selected vector object', () => {
    const project = makeProject({
      data: {
        type: 'vector_path' as const,
        path_data: 'M 0 0 L 10 0 L 10 10 Z M 20 20 L 30 20 L 30 30 Z',
        closed: true,
      },
    });
    const breakApart = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'], breakApart });

    render(<PropertiesPanel />);

    const button = screen.getByRole('button', { name: 'Break Apart' });
    expect(button.className).toContain('w-7');
    fireEvent.click(button);
    expect(breakApart).toHaveBeenCalledWith('obj1');
  });

  it('does not show Break Apart for raster objects', () => {
    const project = makeProject({
      data: {
        type: 'raster_image' as const,
        asset_key: 'asset-1',
        original_width_px: 100,
        original_height_px: 100,
      },
    });
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });

    render(<PropertiesPanel />);

    expect(screen.queryByRole('button', { name: 'Break Apart' })).toBeNull();
  });
});

it('a selection change with equal values discards the previous object number draft', () => {
  const project = makeProject({ priority: 0 });
  project.objects.push({ ...project.objects[0], id: 'obj2', name: 'Rect2' });
  const updateObject = vi.fn().mockResolvedValue(undefined);
  useProjectStore.setState({ project, selectedObjectIds: ['obj1'], selectedLayerId: 'l1', updateObject });
  render(<PropertiesPanel />);
  const input = screen.getByLabelText('Cut Priority');
  fireEvent.change(input, { target: { value: '7' } });
  act(() => useProjectStore.getState().selectObjects(['obj2']));
  fireEvent.blur(input);
  expect(updateObject).not.toHaveBeenCalled();
});

it('document replacement discards a number draft even when object IDs and values match', () => {
  const project = makeProject({ priority: 0 });
  const updateObject = vi.fn().mockResolvedValue(undefined);
  useProjectStore.setState({ project, selectedObjectIds: ['obj1'], selectedLayerId: 'l1', updateObject });
  render(<PropertiesPanel />);
  fireEvent.change(screen.getByLabelText('Cut Priority'), { target: { value: '7' } });
  act(() => {
    useProjectStore.getState().setProject(makeProject({ priority: 0 }));
    useProjectStore.getState().selectObjects(['obj1']);
  });
  const nextInput = screen.getByLabelText('Cut Priority');
  expect(nextInput).toHaveProperty('value', '0');
  fireEvent.blur(nextInput);
  expect(updateObject).not.toHaveBeenCalled();
});

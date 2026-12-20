/**
 * Every control of the tool sections (node editing, measure, tabs, warp, radius)
 * and the modifier sections (offset, grid array, circular array) commits the
 * same store or session action arguments, in mm and in inches where lengths are
 * involved. The modifiers are only ever shown as Properties sections.
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { NodeEditingSection } from '../NodeEditingSection';
import { MeasurementPropertiesSection } from '../MeasurementPropertiesSection';
import { TabPropertiesSection } from '../TabPropertiesSection';
import { WarpPropertiesSection } from '../WarpPropertiesSection';
import { RadiusPropertiesSection } from '../RadiusPropertiesSection';
import { OffsetPropertiesSection } from '../OffsetPropertiesSection';
import { GridArrayPropertiesSection } from '../GridArrayPropertiesSection';
import { CircularArrayPropertiesSection } from '../CircularArrayPropertiesSection';
import { useProjectStore } from '../../../stores/projectStore';
import { useUiStore } from '../../../stores/uiStore';
import { useAppStore } from '../../../stores/appStore';
import { useMeasurementStore } from '../../../stores/measurementStore';
import { vectorService } from '../../../services/vectorService';
import { makeAppSettings, makeLayer, makeProject, makeProjectObject } from '../../../test-utils/projectFixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialProject = useProjectStore.getState();
const initialUi = useUiStore.getState();
const initialApp = useAppStore.getState();

beforeEach(() => {
  vi.spyOn(vectorService, 'previewOffsetShapes').mockRejectedValue(new Error('no preview'));
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useProjectStore.setState(initialProject, true);
  useUiStore.setState(initialUi, true);
  useAppStore.setState(initialApp, true);
  useMeasurementStore.getState().clear();
  useMeasurementStore.setState({ mode: 'linear' });
});

const mm = () => useAppStore.setState({ settings: makeAppSettings({ display_unit: 'mm' }) });
const inches = () => useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches' }) });

/** A mode segment or toggle by name, whether it is a radio or a button. */
function control(name: string): HTMLElement {
  return screen.queryByRole('radio', { name }) ?? screen.getByRole('button', { name });
}

/** Whether a mode segment or toggle is the selected one. */
function isOn(name: string): boolean {
  const el = control(name);
  return (el.getAttribute('aria-checked') ?? el.getAttribute('aria-pressed')) === 'true';
}

/** A checkbox by its label text (named, or the only checkbox in its label row). */
function checkbox(text: string): HTMLElement {
  return screen.queryByRole('checkbox', { name: text })
    ?? within(screen.getByText(text).parentElement!).getByRole('checkbox');
}

/** Pick an option by value in a select named by its label (themed or native). */
function pick(label: string, value: string) {
  const themed = screen.queryByRole('combobox', { name: label });
  if (themed && themed.tagName === 'BUTTON') {
    fireEvent.click(themed);
    const option = screen.getByRole('listbox').querySelector(`[role="option"][data-value="${value}"]`);
    if (!option) throw new Error(`no option ${value} in ${label}`);
    fireEvent.click(option);
    return;
  }
  const select = screen.getByText(label).parentElement!.querySelector('select')!;
  fireEvent.change(select, { target: { value } });
}

/** Whether the option with `value` in the select named `label` is disabled. */
function optionDisabled(label: string, value: string): boolean {
  const themed = screen.queryByRole('combobox', { name: label });
  if (themed && themed.tagName === 'BUTTON') {
    fireEvent.click(themed);
    const option = screen.getByRole('listbox').querySelector(`[role="option"][data-value="${value}"]`)!;
    const disabled = option.getAttribute('aria-disabled') === 'true';
    fireEvent.keyDown(themed, { key: 'Escape' });
    return disabled;
  }
  const select = screen.getByText(label).parentElement!.querySelector('select')!;
  return Array.from(select.options).find((o) => o.value === value)!.disabled;
}

function type(label: string, value: string) {
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
}

function typeAndBlur(label: string, value: string) {
  const input = screen.getByLabelText(label);
  fireEvent.change(input, { target: { value } });
  fireEvent.blur(input);
}

const twoObjects = () => makeProject({
  objects: [
    makeProjectObject({ id: 'obj-1', name: 'Plate' }),
    makeProjectObject({ id: 'obj-2', name: 'Hole', bounds: { min: { x: 20, y: 0 }, max: { x: 30, y: 10 } } }),
  ],
});

describe('node editing', () => {
  const MODES: Array<[string, string]> = [
    ['Select / Move (Esc)', 'select'],
    ['Insert Node (I)', 'insert'],
    ['Insert Midpoint (M)', 'insert_midpoint'],
    ['Break at Node (B)', 'break'],
    ['Delete Node (D)', 'delete_node'],
    ['Delete Segment (X)', 'delete_segment'],
    ['Convert to Line (L)', 'to_line'],
    ['Convert to Smooth (S)', 'to_smooth'],
    ['Convert to Corner (C)', 'to_corner'],
    ['Extend to Intersection (E)', 'extend'],
  ];

  it('each mode sets the node sub mode and reads as pressed', () => {
    useUiStore.setState({ activeTool: 'node', nodeSubMode: 'select' });
    render(<NodeEditingSection />);
    for (const [name, mode] of MODES) {
      fireEvent.click(screen.getByRole('button', { name }));
      expect(useUiStore.getState().nodeSubMode, name).toBe(mode);
      expect(screen.getByRole('button', { name })).toHaveAttribute('aria-pressed', 'true');
    }
  });

  it('Close Path is enabled only for an editable open vector and dispatches close_open', () => {
    const vectorPath = { type: 'vector_path' as const, path_data: 'M0 0L10 10', closed: false };
    useProjectStore.setState({ project: makeProject({ objects: [makeProjectObject({ id: 'p', data: vectorPath as never })] }), selectedObjectIds: ['p'] });
    useUiStore.setState({ activeTool: 'node', nodeEditOpenPathObjectId: null });
    render(<NodeEditingSection />);
    expect(screen.getByRole('button', { name: 'Close Path' })).toBeDisabled();
    act(() => useUiStore.setState({ nodeEditOpenPathObjectId: 'p' }));
    const action = vi.fn();
    window.addEventListener('bb:node-immediate-action', action);
    fireEvent.click(screen.getByRole('button', { name: 'Close Path' }));
    window.removeEventListener('bb:node-immediate-action', action);
    expect((action.mock.calls[0][0] as CustomEvent).detail).toBe('close_open');
    act(() => useProjectStore.setState({ project: makeProject({ objects: [makeProjectObject({ id: 'p', locked: true, data: vectorPath as never })] }) }));
    expect(screen.getByRole('button', { name: 'Close Path' })).toBeDisabled();
  });

  it('the collapse control hides the body and keeps aria-expanded', () => {
    useUiStore.setState({ activeTool: 'node' });
    render(<NodeEditingSection />);
    const toggle = screen.getByRole('button', { name: 'Node Edit' });
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    fireEvent.click(toggle);
    expect(screen.getByRole('button', { name: 'Node Edit' })).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByRole('button', { name: 'Close Path' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Node Edit' }));
    expect(screen.getByRole('button', { name: 'Close Path' })).toBeInTheDocument();
  });
});

describe('measure', () => {
  it('each mode sets the measurement mode', () => {
    useProjectStore.setState({ project: makeProject() });
    render(<MeasurementPropertiesSection />);
    for (const [name, mode] of [['Gap', 'gap'], ['Radius', 'radius'], ['Angle', 'angle'], ['Linear', 'linear']] as const) {
      fireEvent.click(control(name));
      expect(useMeasurementStore.getState().mode, name).toBe(mode);
      expect(isOn(name), name).toBe(true);
    }
  });

  it.each([
    ['mm', mm, '50.00 mm', '30.00 mm'],
    ['inches', inches, '1.969 in', '1.181 in'],
  ] as const)('copy buttons are named by the value and copy it (%s); Clear measurement clears', async (_unit, setUnit, length, horizontal) => {
    setUnit();
    useProjectStore.setState({ project: makeProject() });
    useMeasurementStore.getState().setResult({ kind: 'linear', start: { x: 0, y: 0 }, end: { x: 30, y: 40 }, dxMm: 30, dyMm: 40, lengthMm: 50, angleDeg: 53.13 });
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    render(<MeasurementPropertiesSection />);
    expect(screen.getByRole('button', { name: horizontal })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '53.1°' })).toBeInTheDocument();
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: length })); });
    expect(writeText).toHaveBeenCalledWith(length);
    expect(screen.getByRole('button', { name: 'Copied' })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Clear measurement' }));
    expect(useMeasurementStore.getState().result).toBeNull();
    expect(screen.queryByRole('button', { name: 'Clear measurement' })).toBeNull();
  });
});

describe('tabs', () => {
  function mountTabs(layerOverrides = {}) {
    const updateCutEntry = vi.fn().mockResolvedValue(true);
    const clearTabs = vi.fn().mockResolvedValue(undefined);
    const project = makeProject({
      layers: [makeLayer(layerOverrides)],
      objects: [makeProjectObject({ id: 'obj-1', tabs: [{ subpath_index: 0, position: 0.5 }] } as never)],
    });
    useProjectStore.setState({ project, selectedObjectIds: ['obj-1'], updateCutEntry, clearTabs });
    render(<TabPropertiesSection />);
    return { updateCutEntry, clearTabs };
  }
  const widthOf = (spy: ReturnType<typeof vi.fn>) => (spy.mock.calls[spy.mock.calls.length - 1][2] as { vector_settings: { tab_width_mm: number } }).vector_settings.tab_width_mm;

  it('Width commits on blur in mm and in inches; a non-number writes nothing', () => {
    mm();
    const { updateCutEntry } = mountTabs();
    fireEvent.change(screen.getByLabelText('Width (mm)'), { target: { value: '4.5' } });
    expect(updateCutEntry).not.toHaveBeenCalled();
    fireEvent.blur(screen.getByLabelText('Width (mm)'));
    expect(updateCutEntry).toHaveBeenCalledWith('layer-1', 'entry-1', expect.anything());
    expect(widthOf(updateCutEntry)).toBe(4.5);
    typeAndBlur('Width (mm)', 'abc');
    expect(updateCutEntry).toHaveBeenCalledTimes(1);
    cleanup();
    inches();
    const second = mountTabs();
    typeAndBlur('Width (in)', '0.2');
    expect(widthOf(second.updateCutEntry)).toBeCloseTo(5.08, 6);
  });

  it('Width is disabled on a layer with no line, cut, score or offset fill entry', () => {
    mountTabs({ operation: 'fill' });
    expect(screen.getByLabelText('Width (mm)')).toBeDisabled();
  });

  it('shows the count and Clear removes the placed tabs', async () => {
    const { clearTabs } = mountTabs();
    expect(screen.getByText('Tabs: 1')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Clear' }));
    await waitFor(() => expect(clearTabs).toHaveBeenCalledWith('obj-1'));
  });

  it('with nothing selected Clear is disabled and the empty text shows', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: [], selectedLayerId: 'layer-1' });
    render(<TabPropertiesSection />);
    expect(screen.getByText('Select an object to edit its properties')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Clear' })).toBeDisabled();
  });
});

describe('warp', () => {
  it('4 and 16 point modes set the mesh deform mode, named by their long names', () => {
    useUiStore.setState({ activeTool: 'warp', meshDeformMode: 'warp' });
    render(<WarpPropertiesSection />);
    expect(isOn('Warp Selection (4 Points)')).toBe(true);
    fireEvent.click(control('Deform Selection (16 Points)'));
    expect(useUiStore.getState().meshDeformMode).toBe('mesh');
    expect(screen.queryByText('Drag a grid handle to deform selected vector geometry')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Help' }));
    expect(screen.getByText('Drag a grid handle to deform selected vector geometry')).toBeInTheDocument();
    fireEvent.click(control('Warp Selection (4 Points)'));
    expect(useUiStore.getState().meshDeformMode).toBe('warp');
    expect(screen.getByText('Drag a corner handle to warp selected vector geometry')).toBeInTheDocument();
  });
});

describe('radius', () => {
  it('R commits on blur in mm and in inches; a non-number writes nothing', () => {
    mm();
    useUiStore.setState({ activeTool: 'radius', radiusToolValue: 5 });
    render(<RadiusPropertiesSection />);
    typeAndBlur('R mm', '7');
    expect(useUiStore.getState().radiusToolValue).toBe(7);
    typeAndBlur('R mm', 'x');
    expect(useUiStore.getState().radiusToolValue).toBe(7);
    cleanup();
    inches();
    render(<RadiusPropertiesSection />);
    typeAndBlur('R in', '0.5');
    expect(useUiStore.getState().radiusToolValue).toBeCloseTo(12.7, 6);
  });
});

describe('offset', () => {
  const mount = (onClose = vi.fn()) => {
    useProjectStore.setState({ project: makeProject() });
    render(<OffsetPropertiesSection objectIds={['obj-1']} onClose={onClose} />);
    return onClose;
  };

  it('Distance, Direction, Corner Style and Delete original reach offsetShapes (mm)', async () => {
    mm();
    const spy = vi.spyOn(useProjectStore.getState(), 'offsetShapes').mockResolvedValue(undefined);
    const onClose = mount();
    type('Distance (mm)', '2.5');
    pick('Direction', 'inward');
    pick('Corner Style', 'bevel');
    fireEvent.click(checkbox('Delete original'));
    fireEvent.click(screen.getByTestId('offset-submit'));
    await waitFor(() => expect(spy).toHaveBeenCalledWith(['obj-1'], 2.5, 'inward', 'bevel', true));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it('Distance in inches is converted to mm', async () => {
    inches();
    const spy = vi.spyOn(useProjectStore.getState(), 'offsetShapes').mockResolvedValue(undefined);
    mount();
    type('Distance (in)', '0.1');
    fireEvent.click(screen.getByTestId('offset-submit'));
    await waitFor(() => expect(spy).toHaveBeenCalled());
    expect(spy.mock.calls[0][1]).toBeCloseTo(2.54, 6);
  });

  it('every argument in inches reaches offsetShapes in mm', async () => {
    inches();
    const spy = vi.spyOn(useProjectStore.getState(), 'offsetShapes').mockResolvedValue(undefined);
    mount();
    type('Distance (in)', '0.25');
    pick('Direction', 'both');
    pick('Corner Style', 'round');
    fireEvent.click(checkbox('Delete original'));
    fireEvent.click(screen.getByTestId('offset-submit'));
    await waitFor(() => expect(spy).toHaveBeenCalledWith(['obj-1'], expect.closeTo(6.35, 6), 'both', 'round', true));
  });

  it('Cancel closes without applying', () => {
    const spy = vi.spyOn(useProjectStore.getState(), 'offsetShapes').mockResolvedValue(undefined);
    const onClose = mount();
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(spy).not.toHaveBeenCalled();
  });
});

describe('grid array', () => {
  const mount = (onClose = vi.fn()) => {
    useProjectStore.setState({ project: makeProject() });
    render(<GridArrayPropertiesSection objectIds={['obj-1']} onClose={onClose} />);
    return onClose;
  };

  it('every count, length, mode and toggle reaches gridArray (mm)', async () => {
    mm();
    const spy = vi.spyOn(useProjectStore.getState(), 'gridArray').mockResolvedValue(undefined);
    const onClose = mount();
    type('Columns', '3');
    pick('Y Axis Mode', 'total');
    expect(screen.getByLabelText('Rows')).toBeDisabled();
    expect(screen.getByLabelText('Total Height (mm)')).toBeEnabled();
    type('Total Height (mm)', '40');
    type('H Spacing (mm)', '6');
    type('V Spacing (mm)', '7');
    pick('Spacing Mode', 'edgeToEdge');
    fireEvent.click(checkbox('Mirror Alternate Cols'));
    fireEvent.click(checkbox('Mirror Alternate Rows'));
    type('X Column Shift (mm)', '1');
    type('Y Row Shift (mm)', '2');
    fireEvent.click(checkbox('Half Shift (Brickwork)'));
    fireEvent.click(checkbox('Reverse Horizontal'));
    fireEvent.click(checkbox('Reverse Vertical'));
    expect(screen.queryByLabelText('Random Seed')).toBeNull();
    fireEvent.click(checkbox('Random Orientation'));
    type('Random Seed', '7');
    fireEvent.click(checkbox('Group Results'));
    fireEvent.click(checkbox('Create Virtual Array'));
    fireEvent.click(screen.getByTestId('grid-array-submit'));
    await waitFor(() => expect(spy).toHaveBeenCalledWith({
      objectIds: ['obj-1'],
      rows: 2,
      cols: 3,
      sizingModeX: 'count',
      sizingModeY: 'total',
      totalWidthMm: undefined,
      totalHeightMm: 40,
      hSpacingMm: 6,
      vSpacingMm: 7,
      spacingMode: 'edgeToEdge',
      mirrorAlternateCols: true,
      mirrorAlternateRows: true,
      xColShiftMm: 1,
      yRowShiftMm: 2,
      halfShift: true,
      reverseH: true,
      reverseV: true,
      randomOrientation: true,
      randomSeed: 7,
      groupResults: true,
      createVirtual: true,
      autoIncrementText: false,
      textIncrement: 1,
    }));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it('lengths in inches are converted to mm, and X Axis Mode total disables Columns', async () => {
    inches();
    const spy = vi.spyOn(useProjectStore.getState(), 'gridArray').mockResolvedValue(undefined);
    mount();
    pick('X Axis Mode', 'total');
    expect(screen.getByLabelText('Columns')).toBeDisabled();
    type('Total Width (in)', '2');
    type('H Spacing (in)', '0.5');
    fireEvent.click(screen.getByTestId('grid-array-submit'));
    await waitFor(() => expect(spy).toHaveBeenCalled());
    const call = spy.mock.calls[0][0];
    expect(call.sizingModeX).toBe('total');
    expect(call.totalWidthMm).toBeCloseTo(50.8, 6);
    expect(call.hSpacingMm).toBeCloseTo(12.7, 6);
  });

  it('every count, length, mode and toggle in inches reaches gridArray in mm', async () => {
    inches();
    const spy = vi.spyOn(useProjectStore.getState(), 'gridArray').mockResolvedValue(undefined);
    mount();
    type('Columns', '3');
    pick('Y Axis Mode', 'total');
    type('Total Height (in)', '2');
    type('H Spacing (in)', '0.25');
    type('V Spacing (in)', '0.5');
    pick('Spacing Mode', 'edgeToEdge');
    fireEvent.click(checkbox('Mirror Alternate Cols'));
    fireEvent.click(checkbox('Mirror Alternate Rows'));
    type('X Column Shift (in)', '0.1');
    type('Y Row Shift (in)', '0.2');
    fireEvent.click(checkbox('Half Shift (Brickwork)'));
    fireEvent.click(checkbox('Reverse Horizontal'));
    fireEvent.click(checkbox('Reverse Vertical'));
    fireEvent.click(checkbox('Random Orientation'));
    type('Random Seed', '7');
    fireEvent.click(checkbox('Group Results'));
    fireEvent.click(checkbox('Create Virtual Array'));
    fireEvent.click(screen.getByTestId('grid-array-submit'));
    await waitFor(() => expect(spy).toHaveBeenCalledWith({
      objectIds: ['obj-1'],
      rows: 2,
      cols: 3,
      sizingModeX: 'count',
      sizingModeY: 'total',
      totalWidthMm: undefined,
      totalHeightMm: expect.closeTo(50.8, 6),
      hSpacingMm: expect.closeTo(6.35, 6),
      vSpacingMm: expect.closeTo(12.7, 6),
      spacingMode: 'edgeToEdge',
      mirrorAlternateCols: true,
      mirrorAlternateRows: true,
      xColShiftMm: expect.closeTo(2.54, 6),
      yRowShiftMm: expect.closeTo(5.08, 6),
      halfShift: true,
      reverseH: true,
      reverseV: true,
      randomOrientation: true,
      randomSeed: 7,
      groupResults: true,
      createVirtual: true,
      autoIncrementText: false,
      textIncrement: 1,
    }));
  });

  it('Apply sends the defaults unchanged', async () => {
    mm();
    const spy = vi.spyOn(useProjectStore.getState(), 'gridArray').mockResolvedValue(undefined);
    mount();
    fireEvent.click(screen.getByTestId('grid-array-submit'));
    await waitFor(() => expect(spy).toHaveBeenCalledWith(expect.objectContaining({
      objectIds: ['obj-1'], rows: 2, cols: 2, sizingModeX: 'count', sizingModeY: 'count', hSpacingMm: 5, vSpacingMm: 5, spacingMode: 'centerToCenter',
    })));
  });

  // The validation text is reachable: a count typed below 1 shows it (the field reports every edit).
  // A total typed as 0 or below snaps back to the footprint, so the total half of the text cannot be
  // triggered; a total smaller than one object only fits fewer copies.
  it.each([
    ['mm', 'Rows', '0', null, true],
    ['mm', 'Rows', '-3', null, true],
    ['mm', 'Columns', '0', null, true],
    ['mm', 'Columns', '-1', null, true],
    ['inches', 'Rows', '0', null, true],
    ['mm', 'Rows', '', null, false],
    ['mm', 'Total Width (mm)', '0', 'X Axis Mode', false],
    ['mm', 'Total Width (mm)', '-5', 'X Axis Mode', false],
    ['mm', 'Total Width (mm)', '', 'X Axis Mode', false],
    ['mm', 'Total Width (mm)', '3', 'X Axis Mode', false],
    ['mm', 'Total Height (mm)', '0', 'Y Axis Mode', false],
    ['mm', 'Total Height (mm)', '-5', 'Y Axis Mode', false],
    ['inches', 'Total Width (in)', '0', 'X Axis Mode', false],
    ['inches', 'Total Height (in)', '0.05', 'Y Axis Mode', false],
  ] as const)('boundary input (%s) %s = "%s": validation text shown is %s', (unit, label, value, mode, shown) => {
    if (unit === 'mm') mm(); else inches();
    mount();
    if (mode) pick(mode, 'total');
    type(label, value);
    expect(screen.queryByText(/Count values must be at least 1/) !== null).toBe(shown);
    expect(screen.getByTestId('grid-array-submit')).toHaveProperty('disabled', shown);
  });

  it('a total typed as 0 or below snaps back to the footprint', () => {
    mm();
    mount();
    pick('X Axis Mode', 'total');
    type('Total Width (mm)', '-5');
    expect(screen.getByLabelText('Total Width (mm)')).toHaveValue(10);
  });

  it('an invalid count disables Apply and shows the validation text', () => {
    mm();
    mount();
    type('Rows', '0');
    expect(screen.getByTestId('grid-array-submit')).toBeDisabled();
    expect(screen.getByText(/Count values must be at least 1/)).toBeInTheDocument();
  });

  it('Cancel closes without applying', () => {
    const spy = vi.spyOn(useProjectStore.getState(), 'gridArray').mockResolvedValue(undefined);
    const onClose = mount();
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(spy).not.toHaveBeenCalled();
  });
});

describe('circular array', () => {
  const mount = (objectIds = ['obj-1'], onClose = vi.fn()) => {
    useProjectStore.setState({ project: twoObjects() });
    render(<CircularArrayPropertiesSection objectIds={objectIds} onClose={onClose} />);
    return onClose;
  };

  it('count, radius, explicit center, angles and toggles reach circularArray (mm)', async () => {
    mm();
    const spy = vi.spyOn(useProjectStore.getState(), 'circularArray').mockResolvedValue(undefined);
    const onClose = mount();
    type('Count', '8');
    type('Radius (mm)', '30');
    expect(screen.queryByLabelText('Center X (mm)')).toBeNull();
    pick('Center Mode', 'explicit');
    type('Center X (mm)', '10');
    type('Center Y (mm)', '20');
    type('Start Angle (deg)', '15');
    type('End Angle (deg)', '180');
    expect(screen.getByText('23.6°')).toBeInTheDocument();
    fireEvent.click(checkbox('Rotate Copies'));
    fireEvent.click(checkbox('Group Results'));
    fireEvent.click(checkbox('Create Virtual Array'));
    fireEvent.click(screen.getByTestId('circular-array-submit'));
    await waitFor(() => expect(spy).toHaveBeenCalledWith({
      objectIds: ['obj-1'],
      count: 8,
      radiusMm: 30,
      rotateCopies: false,
      centerObjectId: undefined,
      centerX: 10,
      centerY: 20,
      startAngleDeg: 15,
      endAngleDeg: 180,
      groupResults: true,
      createVirtual: true,
      autoIncrementText: false,
      textIncrement: 1,
    }));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it('radius and center in inches are converted to mm', async () => {
    inches();
    const spy = vi.spyOn(useProjectStore.getState(), 'circularArray').mockResolvedValue(undefined);
    mount();
    type('Radius (in)', '1');
    pick('Center Mode', 'explicit');
    type('Center X (in)', '2');
    fireEvent.click(screen.getByTestId('circular-array-submit'));
    await waitFor(() => expect(spy).toHaveBeenCalled());
    const call = spy.mock.calls[0][0];
    expect(call.radiusMm).toBeCloseTo(25.4, 6);
    expect(call.centerX).toBeCloseTo(50.8, 6);
  });

  it('every argument in inches reaches circularArray in mm', async () => {
    inches();
    const spy = vi.spyOn(useProjectStore.getState(), 'circularArray').mockResolvedValue(undefined);
    mount();
    type('Count', '8');
    type('Radius (in)', '1');
    pick('Center Mode', 'explicit');
    type('Center X (in)', '2');
    type('Center Y (in)', '0.5');
    type('Start Angle (deg)', '15');
    type('End Angle (deg)', '180');
    fireEvent.click(checkbox('Rotate Copies'));
    fireEvent.click(checkbox('Group Results'));
    fireEvent.click(checkbox('Create Virtual Array'));
    fireEvent.click(screen.getByTestId('circular-array-submit'));
    await waitFor(() => expect(spy).toHaveBeenCalledWith({
      objectIds: ['obj-1'],
      count: 8,
      radiusMm: expect.closeTo(25.4, 6),
      rotateCopies: false,
      centerObjectId: undefined,
      centerX: expect.closeTo(50.8, 6),
      centerY: expect.closeTo(12.7, 6),
      startAngleDeg: 15,
      endAngleDeg: 180,
      groupResults: true,
      createVirtual: true,
      autoIncrementText: false,
      textIncrement: 1,
    }));
  });

  it('Object as center is disabled for one object; with two it picks the center object', async () => {
    const spy = vi.spyOn(useProjectStore.getState(), 'circularArray').mockResolvedValue(undefined);
    mount();
    expect(optionDisabled('Center Mode', 'chooseObject')).toBe(true);
    cleanup();
    mount(['obj-1', 'obj-2']);
    expect(optionDisabled('Center Mode', 'chooseObject')).toBe(false);
    pick('Center Mode', 'chooseObject');
    expect(screen.getByTestId('center-object-select')).toBeInTheDocument();
    pick('Center Object', 'obj-1');
    fireEvent.click(screen.getByTestId('circular-array-submit'));
    await waitFor(() => expect(spy).toHaveBeenCalledWith(expect.objectContaining({ centerObjectId: 'obj-1', centerX: undefined })));
  });

  it('Cancel closes without applying', () => {
    const spy = vi.spyOn(useProjectStore.getState(), 'circularArray').mockResolvedValue(undefined);
    const onClose = mount();
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(spy).not.toHaveBeenCalled();
  });
});

describe.each([
  ['offset', (onClose: () => void) => <OffsetPropertiesSection objectIds={['obj-1']} onClose={onClose} />],
  ['grid array', (onClose: () => void) => <GridArrayPropertiesSection objectIds={['obj-1']} onClose={onClose} />],
  ['circular array', (onClose: () => void) => <CircularArrayPropertiesSection objectIds={['obj-1']} onClose={onClose} />],
] as const)('%s section', (_name, renderSection) => {
  it('Escape closes it once', () => {
    mm();
    useProjectStore.setState({ project: makeProject() });
    const onClose = vi.fn();
    render(renderSection(onClose));
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});

describe('look and naming (Task 11)', () => {
  it.each([
    ['node', () => { useUiStore.setState({ activeTool: 'node' }); render(<NodeEditingSection />); }, 'Node Edit'],
    ['measure', () => { useProjectStore.setState({ project: makeProject() }); render(<MeasurementPropertiesSection />); }, 'Measure'],
    ['tabs', () => { useProjectStore.setState({ project: makeProject() }); render(<TabPropertiesSection />); }, 'Tabs'],
    ['warp', () => { render(<WarpPropertiesSection />); }, 'Warp'],
    ['radius', () => { render(<RadiusPropertiesSection />); }, 'Radius Tool'],
    ['offset', () => { useProjectStore.setState({ project: makeProject() }); render(<OffsetPropertiesSection objectIds={['obj-1']} onClose={vi.fn()} />); }, 'Offset shapes'],
    ['grid array', () => { useProjectStore.setState({ project: makeProject() }); render(<GridArrayPropertiesSection objectIds={['obj-1']} onClose={vi.fn()} />); }, 'Grid array'],
    ['circular array', () => { useProjectStore.setState({ project: makeProject() }); render(<CircularArrayPropertiesSection objectIds={['obj-1']} onClose={vi.fn()} />); }, 'Circular array'],
  ] as const)('%s: the heading is a Section heading whose collapse button carries aria-expanded; its icon is not accent', (_name, mount, title) => {
    mount();
    const toggle = screen.getByRole('button', { name: title });
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(toggle.closest('h4')).not.toBeNull();
    expect(toggle.innerHTML).not.toContain('text-bb-accent');
    expect(toggle.className).not.toMatch(/uppercase/);
  });

  it('node modes are icon buttons named with their shortcut, with an app tooltip instead of a native title', () => {
    vi.useFakeTimers();
    try {
      useUiStore.setState({ activeTool: 'node', nodeSubMode: 'select' });
      render(<NodeEditingSection />);
      const insert = screen.getByRole('button', { name: 'Insert Node (I)' });
      expect(insert).not.toHaveAttribute('title');
      fireEvent.mouseEnter(insert);
      act(() => { vi.advanceTimersByTime(500); });
      expect(screen.getByRole('tooltip')).toHaveTextContent('Insert Node (I)');
    } finally {
      vi.useRealTimers();
    }
  });

  it('measure modes and warp modes are radio groups', () => {
    useProjectStore.setState({ project: makeProject() });
    render(<><MeasurementPropertiesSection /><WarpPropertiesSection /></>);
    const modes = screen.getByRole('radiogroup', { name: 'Measurement modes' });
    expect(within(modes).getAllByRole('radio').map((r) => r.textContent)).toEqual(['Linear', 'Angle', 'Radius', 'Gap']);
    const warp = screen.getByRole('radiogroup', { name: 'Warp' });
    expect(within(warp).getAllByRole('radio').map((r) => r.getAttribute('aria-label'))).toEqual(['Warp Selection (4 Points)', 'Deform Selection (16 Points)']);
  });

  it('a measurement copy button keeps the value as its name and shows "Copy value" as an app tooltip', () => {
    vi.useFakeTimers();
    try {
      useProjectStore.setState({ project: makeProject() });
      useMeasurementStore.getState().setResult({ kind: 'linear', start: { x: 0, y: 0 }, end: { x: 30, y: 40 }, dxMm: 30, dyMm: 40, lengthMm: 50, angleDeg: 53.13 });
      render(<MeasurementPropertiesSection />);
      const value = screen.getByRole('button', { name: '53.1°' });
      expect(value).not.toHaveAttribute('title');
      fireEvent.mouseEnter(value);
      act(() => { vi.advanceTimersByTime(500); });
      expect(screen.getByRole('tooltip')).toHaveTextContent('Copy value');
    } finally {
      vi.useRealTimers();
    }
  });

  it('tabs Clear is busy while clearing', async () => {
    let finish: () => void = () => {};
    const clearTabs = vi.fn(() => new Promise<void>((resolve) => { finish = resolve; }));
    useProjectStore.setState({
      project: makeProject({ objects: [makeProjectObject({ id: 'obj-1', tabs: [{ subpath_index: 0, position: 0.5 }] } as never)] }),
      selectedObjectIds: ['obj-1'],
      clearTabs,
    });
    render(<TabPropertiesSection />);
    fireEvent.click(screen.getByRole('button', { name: 'Clear' }));
    expect(screen.getByRole('button', { name: 'Clear' })).toHaveAttribute('aria-busy', 'true');
    await act(async () => { finish(); });
    expect(screen.getByRole('button', { name: 'Clear' })).not.toHaveAttribute('aria-busy');
  });

  it('grid array: the three selects and every toggle are named', () => {
    useProjectStore.setState({ project: makeProject() });
    render(<GridArrayPropertiesSection objectIds={['obj-1']} onClose={vi.fn()} />);
    for (const name of ['X Axis Mode', 'Y Axis Mode', 'Spacing Mode']) expect(screen.getByRole('combobox', { name })).toBeInTheDocument();
    for (const name of ['Mirror Alternate Cols', 'Mirror Alternate Rows', 'Half Shift (Brickwork)', 'Reverse Horizontal', 'Reverse Vertical', 'Random Orientation', 'Group Results', 'Create Virtual Array']) {
      expect(screen.getByRole('checkbox', { name })).toBeInTheDocument();
    }
    for (const heading of ['Grid size', 'Spacing', 'Layout', 'Options']) expect(screen.getByRole('heading', { name: heading })).toBeInTheDocument();
  });

  it('circular array: the selects and every toggle are named', () => {
    useProjectStore.setState({ project: twoObjects() });
    render(<CircularArrayPropertiesSection objectIds={['obj-1', 'obj-2']} onClose={vi.fn()} />);
    expect(screen.getByRole('combobox', { name: 'Center Mode' })).toBeInTheDocument();
    pick('Center Mode', 'chooseObject');
    expect(screen.getByRole('combobox', { name: 'Center Object' })).toHaveAttribute('data-testid', 'center-object-select');
    for (const name of ['Rotate Copies', 'Group Results', 'Create Virtual Array']) expect(screen.getByRole('checkbox', { name })).toBeInTheDocument();
  });

  it('Apply is the primary button and Cancel is quiet', () => {
    useProjectStore.setState({ project: makeProject() });
    render(<GridArrayPropertiesSection objectIds={['obj-1']} onClose={vi.fn()} />);
    expect(screen.getByTestId('grid-array-submit').className).toContain('bg-bb-accent');
    expect(screen.getByRole('button', { name: 'Cancel' }).className).toContain('bg-transparent');
  });
});

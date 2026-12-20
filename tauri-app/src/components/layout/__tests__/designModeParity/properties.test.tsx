/**
 * Design mode parity, Properties panel (parity Part 11 and 10.19): empty
 * states, multi and single selection, Transform, layer assignment, Arrange,
 * the image object panel, text and the font picker, tool sections and the
 * modifier sections.
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, screen, within } from '@testing-library/react';
import { PropertiesPanel } from '../../../properties/PropertiesPanel';
import { useProjectStore } from '../../../../stores/projectStore';
import { useUiStore } from '../../../../stores/uiStore';
import { chooseOptionByValueSync, optionLabels, selectedOptionLabel } from '../../../../test-utils/selectHelpers';
import { makeLayer } from '../../../../test-utils/projectFixtures';
import {
  circularArraySession,
  inches,
  ellipseSelected,
  gridArraySession,
  groupSelected,
  imageMaskSelected,
  imageSelected,
  lineLayer,
  measureTool,
  multiSelected,
  nodeTool,
  noProject,
  offsetSession,
  polygonSelected,
  radiusTool,
  rectSelected,
  renderDesign,
  renderSurface,
  resetDesignStores,
  starSelected,
  tabsTool,
  textOnPath,
  textSelected,
  textTool,
  warpTool,
  wideBottomDock,
} from './fixtures';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(async (command: string) => (command === 'get_system_fonts' ? ['Arial', 'Roboto'] : null)),
  convertFileSrc: (p: string) => p,
}));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ onDragDropEvent: vi.fn(async () => () => {}) }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ onDragDropEvent: vi.fn(async () => () => {}), listen: vi.fn(async () => () => {}) }) }));
vi.mock('../../../canvas/Canvas', () => ({ Canvas: () => <div data-testid="canvas-stub" /> }));

afterEach(() => resetDesignStores());

const props = () => within(screen.getByTestId('panel-zone-top-right'));
const card = () => within(screen.getByTestId('properties-card'));

describe('Design parity: Properties empty states and tool cards (11.0, 11.1)', () => {
  it('11.1 no project: "Select an object to edit its properties"', async () => {
    await renderDesign(noProject, { panel: 'properties' });
    expect(props().getByText('Select an object to edit its properties')).toBeInTheDocument();
    expect(screen.queryByTestId('properties-card')).toBeNull();
  });

  it('11.1 a project with nothing selected shows the same empty text from PropertiesPanel', async () => {
    await renderDesign(lineLayer, { panel: 'properties' });
    expect(props().getByText('Select an object to edit its properties')).toBeInTheDocument();
  });

  it.each([
    ['measure', measureTool, 'measurement-tool-card'],
    ['node', nodeTool, 'node-editing-card'],
    ['radius', radiusTool, 'radius-tool-card'],
  ])('11.1 the %s tool card', async (_tool, fixture, id) => {
    await renderDesign(fixture, { panel: 'properties' });
    expect(screen.getByTestId(id)).toBeInTheDocument();
  });

  it('11.1 the text tool shows TextDefaultsSection in text-defaults-card, in the panel and when PropertiesPanel is direct', async () => {
    await renderDesign(textTool, { panel: 'properties' });
    expect(props().getByText('Text tool')).toBeInTheDocument();
    // Task 10: the panel goes through PropertiesPanel, so both paths show the same card.
    expect(within(screen.getByTestId('text-defaults-card')).getByTestId('text-defaults-section')).toBeInTheDocument();
    resetDesignStores();
    await renderSurface(textTool, <PropertiesPanel />);
    expect(screen.getByTestId('text-defaults-card')).toBeInTheDocument();
  });

  it('11.1 warp, tabs and modifier cards render with nothing selected', async () => {
    await renderSurface(() => { warpTool(); }, <PropertiesPanel />);
    // The warp fixture selects a rectangle; clear it to reach the tool card.
    await act(async () => { useProjectStore.setState({ selectedObjectIds: [] }); });
    expect(screen.getByTestId('warp-tool-card')).toBeInTheDocument();
    await act(async () => { useUiStore.getState().setActiveTool('tabs'); });
    expect(screen.getByTestId('tab-tool-card')).toBeInTheDocument();
    await act(async () => {
      useUiStore.getState().setActiveTool('select');
      useUiStore.setState({ modifierPropertiesSession: { kind: 'offset', objectIds: ['obj-rect'] } as never });
    });
    expect(screen.getByTestId('modifier-properties-card')).toBeInTheDocument();
  });
});

describe('Design parity: multi-selection (11.2, 11.5, 11.6)', () => {
  it('11.2 count, batch Visible, help, booleans', async () => {
    await renderDesign(multiSelected, { panel: 'properties' });
    expect(card().getByText('3 objects selected')).toBeInTheDocument();
    expect(card().getByTestId('batch-visible')).toBeChecked();
    expect(card().getByRole('checkbox', { name: 'Visible' })).toBe(card().getByTestId('batch-visible'));
    expect(card().getByText('Hidden objects are excluded from the job. Restore them in the Outliner.')).toBeInTheDocument();
    expect(card().getByText('Boolean Operations')).toBeInTheDocument();
    for (const name of ['Union', 'Subtract A − (B…)', 'Subtract B − (A…)', 'Intersect', 'Exclude']) {
      expect(card().getByRole('button', { name }), name).toBeEnabled();
    }
  });

  it('11.5 the Layer select with options and the assignment help', async () => {
    await renderDesign(multiSelected, { panel: 'properties' });
    // Task 8: the shared Select (was a native select); options read through the helpers.
    expect(card().getByRole('combobox', { name: 'Layer' })).toBeInTheDocument();
    expect(optionLabels('Layer')).toContain('Cut Layer · Line');
    expect(card().getByText(/Moves only the selected object\(s\)/)).toBeInTheDocument();
  });

  it('11.6 Arrange, Align and Distribute with every button', async () => {
    await renderDesign(multiSelected, { panel: 'properties' });
    const section = within(screen.getByTestId('selection-arrange-section'));
    expect(section.getByText('Arrange')).toBeInTheDocument();
    expect(section.getByRole('button', { name: 'Group' })).toBeEnabled();
    expect(section.getByRole('button', { name: 'Ungroup' })).toBeDisabled();
    expect(section.getByRole('group', { name: 'Align' })).toBeInTheDocument();
    for (const name of ['Align Left', 'Align Right', 'Align Top', 'Align Bottom', 'Align Vertical Centers', 'Align Horizontal Centers']) {
      expect(section.getByRole('button', { name }), name).toBeEnabled();
    }
    expect(section.getByRole('group', { name: 'Distribute' })).toBeInTheDocument();
    expect(section.getByRole('button', { name: 'Distribute H-Centered' })).toBeEnabled();
    expect(section.getByRole('button', { name: 'Distribute V-Centered' })).toBeEnabled();
  });

  it('11.2 an image and a closed shape: Use as Image Mask with Keep Inside and Keep Outside', async () => {
    await renderDesign(imageMaskSelected, { panel: 'properties' });
    const section = within(screen.getByTestId('image-mask-section'));
    expect(section.getByText('Use as Image Mask')).toBeInTheDocument();
    expect(section.getByRole('button', { name: 'Keep Inside' })).toBeInTheDocument();
    expect(section.getByRole('button', { name: 'Keep Outside' })).toBeInTheDocument();
  });

  it('Task 8: the batch Visible checkbox becomes the shared Toggle with the tri-state kept', async () => {
    await renderDesign(() => {
      multiSelected();
      const project = useProjectStore.getState().project!;
      useProjectStore.setState({
        project: { ...project, objects: project.objects.map((o, i) => (i === 1 ? { ...o, visible: false } : o)) },
      });
    }, { panel: 'properties' });
    const visible = card().getByRole('checkbox', { name: 'Visible' }) as HTMLInputElement;
    expect(visible).toBe(card().getByTestId('batch-visible'));
    expect(visible).not.toBeChecked();
    expect(visible).toBePartiallyChecked();
    // The shared Toggle row: label first, then the drawn box.
    expect(visible.closest('label')?.firstElementChild).toHaveTextContent('Visible');
  });
});

describe('Design parity: single selection (11.3) and Transform (11.4)', () => {
  it('11.3 name, Show, help, Power Scale, Cut Priority, Vector and Break Apart', async () => {
    await renderDesign(rectSelected, { panel: 'properties' });
    expect(card().getByLabelText('Name')).toHaveValue('Rect 1');
    expect(card().getByTestId('object-show-toggle')).toHaveAccessibleName('Show');
    expect(card().getByTestId('object-visibility-help')).toBeInTheDocument();
    expect(card().getByRole('slider', { name: 'Power Scale %' })).toHaveAttribute('data-testid', 'properties-power-scale-slider');
    expect(card().getByText('Multiplies this object’s layer power without changing the layer.')).toBeInTheDocument();
    expect(card().getByLabelText('Cut Priority')).toBeInTheDocument();
    expect(card().getByText('Lower values run earlier when Priority optimization is enabled.')).toBeInTheDocument();
    expect(within(card().getByTestId('vector-actions-section')).getByText('Vector')).toBeInTheDocument();
    expect(card().getByRole('button', { name: 'Break Apart' })).toBeEnabled();
    expect(card().getByText('Shape')).toBeInTheDocument();
    expect(card().getByLabelText('Corner Radius')).toHaveValue(5);
    expect(card().getByRole('button', { name: 'Convert to Path' })).toBeInTheDocument();
    expect(screen.queryByTestId('selection-arrange-section')).toBeNull();
  });

  it('11.3 ellipse shows the Shape heading with no fields', async () => {
    await renderDesign(ellipseSelected, { panel: 'properties' });
    expect(card().getByText('Shape')).toBeInTheDocument();
    expect(card().queryByLabelText('Corner Radius')).toBeNull();
    expect(card().getByRole('button', { name: 'Convert to Path' })).toBeInTheDocument();
  });

  it('11.3 polygon shows Sides', async () => {
    await renderDesign(polygonSelected, { panel: 'properties' });
    expect(card().getByLabelText('Sides')).toBeInTheDocument();
  });

  it('11.3 star shows Points, Bulge, Ratio, Dual Radius and Ratio 2', async () => {
    await renderDesign(starSelected, { panel: 'properties' });
    for (const label of ['Points', 'Bulge', 'Ratio', 'Ratio 2']) expect(card().getByLabelText(label), label).toBeInTheDocument();
    expect(card().getByRole('checkbox', { name: 'Dual Radius' })).toBeChecked();
  });

  it('11.3 a group: Arrange with Group disabled and Ungroup enabled, no Convert to Path', async () => {
    await renderDesign(groupSelected, { panel: 'properties' });
    const section = within(screen.getByTestId('selection-arrange-section'));
    expect(section.getByRole('button', { name: 'Group' })).toBeDisabled();
    expect(section.getByRole('button', { name: 'Ungroup' })).toBeEnabled();
    expect(section.queryByRole('group', { name: 'Align' })).toBeNull();
    expect(card().queryByRole('button', { name: 'Convert to Path' })).toBeNull();
  });

  it('11.4 Transform heading, actions, anchors, unit toggle, fields and locks', async () => {
    await renderDesign(rectSelected, { panel: 'properties' });
    const transform = within(screen.getByTestId('transform-section'));
    expect(within(screen.getByTestId('transform-title-bar')).getByText('Transform')).toBeInTheDocument();
    expect(transform.getByRole('button', { name: 'Center on Page' })).toBeEnabled();
    expect(transform.getByRole('button', { name: 'Fit Selection' })).toBeEnabled();
    // Lock all names its next action, so it carries no aria-pressed (Task 9).
    expect(transform.getByRole('button', { name: 'Lock all transforms' })).not.toHaveAttribute('aria-pressed');
    for (const name of ['Top left', 'Top center', 'Top right', 'Center left', 'Center', 'Center right', 'Bottom left', 'Bottom center', 'Bottom right']) {
      expect(transform.getByRole('radio', { name }), name).toHaveAttribute('aria-checked');
    }
    const unit = within(transform.getByRole('radiogroup', { name: 'Display Unit' }));
    expect(unit.getByRole('radio', { name: 'mm' })).toHaveAttribute('aria-checked', 'true');
    expect(unit.getByRole('radio', { name: 'in' })).toHaveAttribute('aria-checked', 'false');
    expect(transform.getAllByRole('spinbutton')).toHaveLength(7);
    for (const label of ['X', 'Y', 'W', 'H', 'SX', 'SY']) expect(transform.getByText(label), label).toBeInTheDocument();
    expect(transform.getByRole('spinbutton', { name: 'Rotation' })).toBeInTheDocument();
    for (const name of ['Move', 'Lock aspect ratio', 'Lock aspect ratio (SX / SY)', 'Size', 'Rotate', 'Shear']) {
      expect(transform.getByRole('button', { name }), name).toBeInTheDocument();
    }
  });

  it('11.4 in inches the unit toggle reads "in" and offers mm', async () => {
    await renderDesign(() => { rectSelected(); inches(); }, { panel: 'properties' });
    const unit = within(screen.getByRole('radiogroup', { name: 'Display Unit' }));
    expect(unit.getByRole('radio', { name: 'in' })).toHaveAttribute('aria-checked', 'true');
    expect(unit.getByRole('radio', { name: 'mm' })).toHaveAttribute('aria-checked', 'false');
  });

  it('wide bottom dock: Properties in the bottom dock uses the wide Transform layout', async () => {
    await renderDesign(() => {
      wideBottomDock();
      rectSelected();
      useUiStore.getState().movePanelBetweenZones('properties', 'top-right', 'bottom');
    });
    await act(async () => { useUiStore.getState().setZoneActiveTab('bottom', 'properties'); });
    const dock = within(screen.getByTestId('bottom-dock'));
    expect(dock.getByTestId('transform-section')).toHaveClass('bb-bottom-transform');
  });

  it('Task 9: the nine anchors are a radiogroup with arrow-key movement', async () => {
    await renderDesign(rectSelected, { panel: 'properties' });
    const group = within(within(screen.getByTestId('transform-section')).getByRole('radiogroup', { name: 'Reference point' }));
    const radios = group.getAllByRole('radio');
    expect(radios).toHaveLength(9);
    const checked = radios.filter((r) => r.getAttribute('aria-checked') === 'true');
    expect(checked).toHaveLength(1);
    expect(radios.filter((r) => r.tabIndex === 0)).toEqual(checked);
    const topLeft = group.getByRole('radio', { name: 'Top left' });
    await act(async () => { fireEvent.click(topLeft); });
    expect(topLeft).toHaveAttribute('aria-checked', 'true');
    await act(async () => { fireEvent.keyDown(topLeft, { key: 'ArrowDown' }); });
    expect(group.getByRole('radio', { name: 'Center left' })).toHaveAttribute('aria-checked', 'true');
    expect(group.getByRole('radio', { name: 'Center left' })).toHaveFocus();
  });
  it('Task 9: the rotation field has an accessible name, not only the glyph', async () => {
    await renderDesign(rectSelected, { panel: 'properties' });
    const transform = within(screen.getByTestId('transform-section'));
    expect(transform.getAllByRole('spinbutton')[6]).toHaveAccessibleName('Rotation');
  });
  it('Task 8: Convert to Path and the image mask buttons become the shared Button', async () => {
    await renderDesign(rectSelected, { panel: 'properties' });
    const convert = card().getByRole('button', { name: 'Convert to Path' });
    expect(convert).toHaveAttribute('type', 'button');
    expect(convert.className).toContain('h-bb-control');
    expect(convert.className).toContain('rounded-bb-control');
    resetDesignStores();
    await renderDesign(imageMaskSelected, { panel: 'properties' });
    for (const name of ['Keep Inside', 'Keep Outside']) {
      const button = within(screen.getByTestId('image-mask-section')).getByRole('button', { name });
      expect(button.className, name).toContain('rounded-bb-control');
      expect(button.className, name).not.toContain('text-xs');
    }
  });
});

describe('Task 8: Properties routing per selection, layer assignment and Arrange', () => {
  const sectionIds = () => ['selection-arrange-section', 'image-mask-section', 'vector-actions-section', 'selection-layer-control']
    .filter((id) => screen.queryByTestId(id) !== null);

  it('a rectangle: Transform, Object rows, Vector, Shape and Convert to Path; no Arrange', async () => {
    await renderDesign(rectSelected, { panel: 'properties' });
    expect(screen.getByTestId('transform-section')).toBeInTheDocument();
    expect(sectionIds()).toEqual(['vector-actions-section', 'selection-layer-control']);
    expect(card().getByRole('switch', { name: 'Show' })).toBe(card().getByTestId('object-show-toggle'));
    expect(card().getByRole('switch', { name: 'Show' })).toHaveAttribute('aria-checked', 'true');
    expect(card().getByText('Shape')).toBeInTheDocument();
    expect(card().getByRole('button', { name: 'Convert to Path' })).toBeInTheDocument();
    // The Vector section is a Section: its heading is a sentence-case h4, never accent coloured.
    const heading = within(screen.getByTestId('vector-actions-section')).getByText('Vector');
    expect(heading.tagName).toBe('H4');
    expect(heading.className).not.toContain('accent');
  });

  it('a group: Arrange with Group and Ungroup only, the layer of its artwork, no Shape or Convert', async () => {
    await renderDesign(groupSelected, { panel: 'properties' });
    expect(sectionIds()).toEqual(['selection-arrange-section', 'selection-layer-control']);
    expect(selectedOptionLabel('Layer')).toBe('Cut Layer · Line');
    const arrange = within(screen.getByTestId('selection-arrange-section'));
    expect(arrange.getAllByRole('button').map((b) => b.getAttribute('aria-label'))).toEqual(['Group', 'Ungroup']);
    expect(card().queryByText('Shape')).toBeNull();
  });

  it('three objects: count, Layer, Visible, Arrange with all ten buttons and Boolean Operations', async () => {
    await renderDesign(multiSelected, { panel: 'properties' });
    expect(sectionIds()).toEqual(['selection-arrange-section', 'selection-layer-control']);
    expect(card().getByText('3 objects selected')).toBeInTheDocument();
    const arrange = within(screen.getByTestId('selection-arrange-section'));
    expect(arrange.getAllByRole('button').map((b) => b.getAttribute('aria-label') ?? b.textContent)).toEqual([
      'Group', 'Ungroup', 'Distribute H-Centered', 'Distribute V-Centered',
      'Align Left', 'Align Right', 'Align Top', 'Align Bottom', 'Align Vertical Centers', 'Align Horizontal Centers',
    ]);
    expect(card().getByText('Boolean Operations')).toBeInTheDocument();
  });

  it('an image: Object rows, the image panel and the image-layer choice; no Vector, Shape or Arrange', async () => {
    await renderDesign(imageSelected, { panel: 'properties' });
    expect(sectionIds()).toEqual(['selection-layer-control']);
    expect(card().getByRole('button', { name: 'Adjust Image' })).toBeInTheDocument();
    expect(optionLabels('Layer')).toEqual(['Image Layer · Image']);
    expect(card().queryByRole('button', { name: 'Convert to Path' })).toBeNull();
  });

  it('layer reassignment goes through reassignLayer with the selection, and re-picking writes nothing', async () => {
    const reassignLayer = vi.fn().mockResolvedValue(true);
    await renderDesign(() => {
      multiSelected();
      const project = useProjectStore.getState().project!;
      useProjectStore.setState({
        project: { ...project, layers: [...project.layers, makeLayer({ id: 'layer-score', name: 'Score Layer', operation: 'score', order_index: 1, color_tag: '#00AA00' })] },
        reassignLayer,
      });
    }, { panel: 'properties' });
    chooseOptionByValueSync('Layer', 'layer-line');
    expect(reassignLayer).not.toHaveBeenCalled();
    chooseOptionByValueSync('Layer', 'layer-score');
    expect(reassignLayer).toHaveBeenCalledWith(['obj-a', 'obj-b', 'obj-c'], 'layer-score');
  });

  it('each arrange button calls the same store action as before', async () => {
    const groupObjects = vi.fn().mockResolvedValue(undefined);
    const alignObjects = vi.fn().mockResolvedValue(undefined);
    const distributeObjects = vi.fn().mockResolvedValue(undefined);
    await renderDesign(() => {
      multiSelected();
      useProjectStore.setState({ groupObjects, alignObjects, distributeObjects });
    }, { panel: 'properties' });
    const arrange = within(screen.getByTestId('selection-arrange-section'));
    fireEvent.click(arrange.getByRole('button', { name: 'Group' }));
    expect(groupObjects).toHaveBeenCalledWith(['obj-a', 'obj-b', 'obj-c']);
    fireEvent.click(arrange.getByRole('button', { name: 'Align Top' }));
    expect(alignObjects).toHaveBeenCalledWith(['obj-a', 'obj-b', 'obj-c'], 'top');
    fireEvent.click(arrange.getByRole('button', { name: 'Distribute V-Centered' }));
    expect(distributeObjects).toHaveBeenCalledWith(['obj-a', 'obj-b', 'obj-c'], 'v_centered');
    resetDesignStores();
    const ungroupObjects = vi.fn().mockResolvedValue(undefined);
    await renderDesign(() => {
      groupSelected();
      useProjectStore.setState({ ungroupObjects });
    }, { panel: 'properties' });
    fireEvent.click(within(screen.getByTestId('selection-arrange-section')).getByRole('button', { name: 'Ungroup' }));
    expect(ungroupObjects).toHaveBeenCalledWith('obj-group');
  });

  it('no project: the shared empty state', async () => {
    await renderDesign(noProject, { panel: 'properties' });
    const title = props().getByText('Select an object to edit its properties');
    expect(title.tagName).toBe('STRONG');
    expect(title.parentElement?.className).toContain('border-dashed');
  });
});

describe('Design parity: image object panel (10.19)', () => {
  it('10.19 Image heading, Adjust, Trace, Export, masks with Clear, polarity and Remove', async () => {
    await renderDesign(imageSelected, { panel: 'properties' });
    expect(card().getByRole('button', { name: 'Adjust Image' })).toBeInTheDocument();
    expect(card().getByRole('button', { name: 'Trace Image' })).toBeInTheDocument();
    expect(card().getByRole('button', { name: 'Export Processed Image...' })).toBeInTheDocument();
    expect(card().getByText('Masks: 1')).toBeInTheDocument();
    expect(card().getByRole('button', { name: 'Clear' })).toBeInTheDocument();
    expect(card().getByText('Mask shape')).toBeInTheDocument();
    // Task 7: the polarity select is the shared Select, named by its mask; Remove's title became a Tooltip and its name.
    const polarity = card().getByRole('combobox', { name: 'Mask shape' });
    expect(polarity).toHaveTextContent('Keep Inside');
    expect(optionLabels('Mask shape')).toEqual(['Keep Inside', 'Keep Outside']);
    const remove = card().getByRole('button', { name: 'Remove mask' });
    expect(remove.querySelector('svg')).not.toBeNull();
    expect(remove).not.toHaveAttribute('title');
    fireEvent.focus(remove);
    expect(screen.getByRole('tooltip')).toHaveTextContent('Remove mask');
  });
});

describe('Design parity: text (11.7, 11.8, 11.9, 11.10)', () => {
  it('11.7 Text heading, Edit on canvas, Content, Personalize Text', async () => {
    await renderDesign(textSelected, { panel: 'properties' });
    expect(within(screen.getByTestId('text-properties-header')).getByText('Text')).toBeInTheDocument();
    const panel = within(screen.getByTestId('text-properties-panel'));
    expect(panel.getByRole('button', { name: 'Edit on canvas' })).toBeInTheDocument();
    expect(panel.getByLabelText('Content')).toBeInTheDocument();
    expect(panel.getByRole('button', { name: 'Personalize Text...' })).toBeEnabled();
  });

  it('11.8 text controls: type, typography, alignment, advanced shape, laser output', async () => {
    await renderDesign(textSelected, { panel: 'properties' });
    const panel = within(screen.getByTestId('text-properties-panel'));
    for (const heading of ['Text type', 'Typography', 'Alignment & spacing', 'Laser output']) {
      expect(panel.getByText(heading), heading).toBeInTheDocument();
    }
    // Task 10: Point/Box and the alignments are radios; Style is two toggles, Bold and Italic
    // (Regular is both off, Bold italic both on).
    for (const name of ['Point', 'Box']) expect(panel.getByRole('radio', { name }), name).toBeInTheDocument();
    for (const name of ['Bold', 'Italic']) expect(panel.getByRole('button', { name }), name).toHaveAttribute('aria-pressed', 'false');
    expect(panel.getAllByRole('radio', { name: /^(Left|Center|Right)$/ })).toHaveLength(3);
    expect(panel.getAllByRole('radio', { name: /^(Top|Middle|Bottom)$/ })).toHaveLength(3);
    expect(panel.getByLabelText(/^Size/)).toBeInTheDocument();
    expect(panel.getByLabelText(/^Tracking/)).toBeInTheDocument();
    expect(panel.getByLabelText(/^Line spacing/)).toBeInTheDocument();
    for (const name of ['Uppercase', 'RTL', 'Weld']) expect(panel.getByRole('checkbox', { name }), name).toBeInTheDocument();
    expect(panel.getByText('Advanced text shape')).toBeInTheDocument();
    const convert = card().getByRole('button', { name: 'Convert to Path' });
    fireEvent.focus(convert);
    expect(screen.getByRole('tooltip')).toHaveTextContent('Convert to Path freezes the lettering into editable cut geometry.');
    fireEvent.blur(convert);
  });

  it('11.8 Box mode shows the width field and Squeeze to fit', async () => {
    await renderDesign(() => {
      textSelected();
      const object = useProjectStore.getState().project!.objects[0];
      if (object.data.type === 'text') object.data.max_width = 40;
    }, { panel: 'properties' });
    const panel = within(screen.getByTestId('text-properties-panel'));
    expect(panel.getByLabelText('Box width (mm)')).toBeInTheDocument();
    expect(panel.getByRole('checkbox', { name: 'Squeeze to fit' })).toBeInTheDocument();
  });

  it('11.7 text on a path: Linked, Select Path, Clear, Baseline Offset', async () => {
    await renderDesign(textOnPath, { panel: 'properties' });
    const panel = within(screen.getByTestId('text-properties-panel'));
    expect(panel.getByText('Linked')).toBeInTheDocument();
    expect(panel.getByRole('button', { name: 'Clear' })).toBeInTheDocument();
    expect(panel.getByLabelText(/^Baseline Offset/)).toBeInTheDocument();
  });

  it('11.9 the font picker opens a searchable list with groups and favourites', async () => {
    await renderDesign(textSelected, { panel: 'properties' });
    const trigger = screen.getByRole('button', { name: /^Font: / });
    expect(trigger).toHaveAttribute('aria-haspopup', 'listbox');
    await act(async () => { fireEvent.click(trigger); });
    expect(screen.getByPlaceholderText('Search fonts')).toHaveAttribute('role', 'combobox');
    expect(screen.getAllByRole('option').length).toBeGreaterThan(0);
    expect(screen.getAllByRole('button', { name: /^Favorite font: / }).length).toBeGreaterThan(0);
    await act(async () => { fireEvent.change(screen.getByPlaceholderText('Search fonts'), { target: { value: 'zzzz-no-font' } }); });
    expect(screen.getByText('No fonts found')).toBeInTheDocument();
  });

  it('11.10 text tool defaults: heading, hint and Text type first', async () => {
    await renderDesign(textTool, { panel: 'properties' });
    expect(props().getByText('Text tool')).toBeInTheDocument();
    expect(props().getByText('Choose Point to click and type, or Box to drag a wrapping region.')).toBeInTheDocument();
    expect(props().getByRole('radio', { name: 'Point' })).toBeInTheDocument();
    expect(props().queryByRole('button', { name: 'Edit on canvas' })).toBeNull();
  });

  it('Task 10: Box width uses the panels.text_properties.box_width key', async () => {
    await renderDesign(() => {
      textSelected();
      const object = useProjectStore.getState().project!.objects[0];
      if (object.data.type === 'text') object.data.max_width = 40;
    }, { panel: 'properties' });
    const panel = within(screen.getByTestId('text-properties-panel'));
    expect(panel.getByLabelText('Box width (mm)')).toBeInTheDocument();
    expect(panel.queryByText(/panels\.text_properties\./)).toBeNull();
  });

  it('Task 10: Point/Box, Style and Align groups become the shared SegmentedControl with group names', async () => {
    for (const fixture of [textSelected, textTool]) {
      await renderDesign(fixture, { panel: 'properties' });
      const zone = props();
      expect(zone.getByRole('radiogroup', { name: 'Mode' })).toBeInTheDocument();
      expect(zone.getByRole('radiogroup', { name: 'Align' })).toBeInTheDocument();
      expect(zone.getByRole('radiogroup', { name: 'V Align' })).toBeInTheDocument();
      const style = zone.getByRole('group', { name: 'Style' });
      expect(within(style).getAllByRole('button').map((b) => b.getAttribute('aria-label'))).toEqual(['Bold', 'Italic']);
      resetDesignStores();
    }
  });
});

describe('Design parity: tool sections (11.11 to 11.16)', () => {
  it('11.12 node editing: heading, ten modes, readout and Close Path', async () => {
    await renderDesign(nodeTool, { panel: 'properties' });
    const section = within(screen.getByTestId('node-editing-section'));
    expect(section.getByRole('button', { name: 'Node Edit' })).toHaveAttribute('aria-expanded', 'true');
    for (const name of ['Select / Move (Esc)', 'Insert Node (I)', 'Insert Midpoint (M)', 'Break at Node (B)', 'Delete Node (D)', 'Delete Segment (X)', 'Convert to Line (L)', 'Convert to Smooth (S)', 'Convert to Corner (C)', 'Extend to Intersection (E)']) {
      expect(section.getByRole('button', { name }), name).toHaveAttribute('aria-pressed');
    }
    expect(section.getByRole('button', { name: 'Close Path' })).toBeDisabled();
  });

  it('11.11 the contextual title bar collapses the body', async () => {
    await renderDesign(nodeTool, { panel: 'properties' });
    const section = within(screen.getByTestId('node-editing-section'));
    await act(async () => { fireEvent.click(section.getByRole('button', { name: 'Node Edit' })); });
    expect(section.getByRole('button', { name: 'Node Edit' })).toHaveAttribute('aria-expanded', 'false');
    expect(section.queryByRole('button', { name: 'Close Path' })).toBeNull();
  });

  it('11.13 measure: heading, modes toolbar, hint and keyboard hint', async () => {
    await renderDesign(measureTool, { panel: 'properties' });
    const section = within(screen.getByTestId('measurement-properties-section'));
    // Task 11: the modes are the shared SegmentedControl (a radio group).
    const modes = section.getByRole('radiogroup', { name: 'Measurement modes' });
    for (const name of ['Linear', 'Angle', 'Radius', 'Gap']) expect(within(modes).getByRole('radio', { name }), name).toBeInTheDocument();
    expect(section.getByText('Click-drag, or click two points')).toBeInTheDocument();
    const help = section.getByRole('button', { name: 'Help' });
    expect(help).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(help);
    expect(section.getByText('Shift constrains angles. Escape clears, then returns to Select.')).toBeInTheDocument();
    expect(section.queryByRole('button', { name: 'Clear measurement' })).toBeNull();
  });

  it('11.14 tabs: heading, Width, count, Clear and hint', async () => {
    await renderDesign(tabsTool, { panel: 'properties' });
    const section = within(screen.getByTestId('tab-properties-section'));
    expect(section.getByLabelText(/^Width/)).toBeEnabled();
    expect(section.getByText('Tabs: 0')).toBeInTheDocument();
    expect(section.getByRole('button', { name: 'Clear' })).toBeDisabled();
    const help = section.getByRole('button', { name: 'Help' });
    expect(help).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(help);
    expect(section.getByText('Click on path to add tab')).toBeInTheDocument();
  });

  it('11.15 warp: heading, 4 and 16 point modes and hint', async () => {
    await renderDesign(warpTool, { panel: 'properties' });
    const section = within(screen.getByTestId('warp-properties-section'));
    // Task 11: the modes are the shared SegmentedControl, keeping their long names.
    expect(section.getByRole('radio', { name: 'Warp Selection (4 Points)' })).toHaveAttribute('aria-checked', 'true');
    expect(section.getByRole('radio', { name: 'Deform Selection (16 Points)' })).toHaveAttribute('aria-checked', 'false');
    const help = section.getByRole('button', { name: 'Help' });
    expect(help).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(help);
    expect(section.getByText('Drag a corner handle to warp selected vector geometry')).toBeInTheDocument();
  });

  it('11.16 radius: heading, R mm and hint', async () => {
    await renderDesign(radiusTool, { panel: 'properties' });
    const section = within(screen.getByTestId('radius-properties-section'));
    expect(section.getByLabelText('R mm')).toBeInTheDocument();
    const help = section.getByRole('button', { name: 'Help' });
    expect(help).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(help);
    expect(section.getByText('Click corner to apply radius fillet')).toBeInTheDocument();
  });
});

describe('Design parity: modifier sections (11.17)', () => {
  it('11.17 offset: Distance, Direction, Corner Style, Delete original, Cancel and Apply', async () => {
    await renderDesign(offsetSession, { panel: 'properties' });
    const section = within(screen.getByTestId('offset-properties-section'));
    // Task 11: the heading is in sentence case.
    expect(section.getByRole('button', { name: 'Offset shapes' })).toHaveAttribute('aria-expanded', 'true');
    expect(section.getByLabelText(/^Distance/)).toBeInTheDocument();
    // Both are already the shared themed Select (combobox + listbox).
    expect(section.getByRole('combobox', { name: 'Direction' })).toBeInTheDocument();
    expect(selectedOptionLabel('Direction')).toBe('Outward');
    expect(optionLabels('Direction')).toEqual(['Outward', 'Inward', 'Both']);
    expect(section.getByRole('combobox', { name: 'Corner Style' })).toBeInTheDocument();
    expect(optionLabels('Corner Style')).toEqual(['Miter', 'Round', 'Bevel']);
    expect(section.getByRole('checkbox', { name: 'Delete original' })).toBeInTheDocument();
    expect(section.getByRole('button', { name: 'Cancel' })).toBeInTheDocument();
    expect(section.getByTestId('offset-submit')).toHaveTextContent('Apply');
  });

  it('11.17 grid array: sections, mode selects, fields, toggles, footprint and Apply', async () => {
    await renderDesign(gridArraySession, { panel: 'properties' });
    const section = within(screen.getByTestId('grid-array-properties-section'));
    // Task 11: "Grid Size" is in sentence case.
    for (const heading of ['Grid size', 'Spacing', 'Layout', 'Options']) expect(section.getByRole('heading', { name: heading }), heading).toBeInTheDocument();
    // Task 11: the three native selects are the shared Select, named by their labels.
    expect(optionLabels('X Axis Mode')).toEqual(['Count', 'Total Width']);
    expect(optionLabels('Y Axis Mode')).toEqual(['Count', 'Total Height']);
    expect(optionLabels('Spacing Mode')).toEqual(['Center to Center', 'Edge to Edge']);
    for (const label of [/^Columns/, /^Total Width/, /^Rows/, /^Total Height/, /^H Spacing/, /^V Spacing/, /^X Column Shift/, /^Y Row Shift/]) {
      expect(section.getByLabelText(label), String(label)).toBeInTheDocument();
    }
    const toggleTexts = ['Mirror Alternate Cols', 'Mirror Alternate Rows', 'Half Shift (Brickwork)', 'Reverse Horizontal', 'Reverse Vertical', 'Random Orientation', 'Group Results', 'Create Virtual Array'];
    for (const text of toggleTexts) expect(section.getByRole('checkbox', { name: text }), text).toBeInTheDocument();
    expect(section.getAllByRole('checkbox')).toHaveLength(toggleTexts.length);
    expect(section.getByText(/Current footprint/)).toBeInTheDocument();
    expect(section.getByTestId('grid-array-submit')).toBeEnabled();
  });

  it('final fix D12: the array sections nest their headings one level below the tool heading', async () => {
    await renderDesign(gridArraySession, { panel: 'properties' });
    let section = within(screen.getByTestId('grid-array-properties-section'));
    expect(section.getByRole('heading', { name: 'Grid array', level: 4 })).toBeInTheDocument();
    for (const heading of ['Grid size', 'Spacing', 'Layout', 'Options']) {
      expect(section.getByRole('heading', { name: heading, level: 5 }), heading).toBeInTheDocument();
    }
    cleanup();
    resetDesignStores();
    await renderDesign(circularArraySession, { panel: 'properties' });
    section = within(screen.getByTestId('circular-array-properties-section'));
    for (const heading of ['Array', 'Center', 'Angles', 'Options']) {
      expect(section.getByRole('heading', { name: heading, level: 5 }), heading).toBeInTheDocument();
    }
    expect(section.getAllByRole('heading', { level: 4 })).toHaveLength(1);
  });

  it('final fix D11: the grid array footprint names its unit once, in mm and in inches', async () => {
    await renderDesign(gridArraySession, { panel: 'properties' });
    let footprint = within(screen.getByTestId('grid-array-properties-section')).getByText(/Current footprint/);
    expect(footprint.textContent).toMatch(/^Current footprint: [\d.]+ × [\d.]+ mm$/);
    cleanup();
    resetDesignStores();
    await renderDesign(() => { gridArraySession(); inches(); }, { panel: 'properties' });
    footprint = within(screen.getByTestId('grid-array-properties-section')).getByText(/Current footprint/);
    expect(footprint.textContent).toMatch(/^Current footprint: [\d.]+ × [\d.]+ in$/);
  });

  it('11.17 circular array: sections, count, radius, center mode, angles, toggles and Apply', async () => {
    await renderDesign(circularArraySession, { panel: 'properties' });
    const section = within(screen.getByTestId('circular-array-properties-section'));
    for (const heading of ['Array', 'Center', 'Angles', 'Options']) expect(section.getByRole('heading', { name: heading }), heading).toBeInTheDocument();
    expect(section.getByLabelText(/^Count/)).toBeInTheDocument();
    expect(section.getByLabelText(/^Radius/)).toBeInTheDocument();
    // Task 11: Center Mode is the shared Select with the disabled option kept.
    expect(optionLabels('Center Mode')).toEqual(['Auto from selection', 'Object as center', 'Explicit X, Y']);
    expect(section.getByLabelText(/^Start Angle/)).toBeInTheDocument();
    expect(section.getByLabelText(/^End Angle/)).toBeInTheDocument();
    expect(section.getByText('Step Angle')).toBeInTheDocument();
    const toggleTexts = ['Rotate Copies', 'Group Results', 'Create Virtual Array'];
    for (const text of toggleTexts) expect(section.getByRole('checkbox', { name: text }), text).toBeInTheDocument();
    expect(section.getAllByRole('checkbox')).toHaveLength(toggleTexts.length);
    expect(section.getByTestId('circular-array-submit')).toBeInTheDocument();
    chooseOptionByValueSync('Center Mode', 'chooseObject');
    expect(section.getByTestId('center-object-select')).toBeInTheDocument();
  });

  it('Task 11: grid and circular array toggles and native selects get accessible names', async () => {
    await renderDesign(gridArraySession, { panel: 'properties' });
    let section = screen.getByTestId('grid-array-properties-section');
    expect(section.querySelector('select')).toBeNull();
    for (const name of ['X Axis Mode', 'Y Axis Mode', 'Spacing Mode']) expect(within(section).getByRole('combobox', { name }), name).toBeInTheDocument();
    for (const box of within(section).getAllByRole('checkbox')) expect(box).toHaveAccessibleName();
    resetDesignStores();
    await renderDesign(circularArraySession, { panel: 'properties' });
    section = screen.getByTestId('circular-array-properties-section');
    expect(section.querySelector('select')).toBeNull();
    expect(within(section).getByRole('combobox', { name: 'Center Mode' })).toBeInTheDocument();
    for (const box of within(section).getAllByRole('checkbox')) expect(box).toHaveAccessibleName();
    chooseOptionByValueSync('Center Mode', 'chooseObject');
    expect(within(section).getByRole('combobox', { name: 'Center Object' })).toHaveAttribute('data-testid', 'center-object-select');
  });
});

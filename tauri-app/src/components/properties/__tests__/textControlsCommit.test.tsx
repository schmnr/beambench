/**
 * Every text control commits the same store write for the selected text object
 * (TextPropertiesPanel -> projectStore.updateObjectData) and for the text tool
 * defaults (TextDefaultsSection -> uiStore.updateTextDefaults): the same
 * controls serve both.
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { TextPropertiesPanel } from '../TextPropertiesPanel';
import { TextDefaultsSection } from '../TextDefaultsSection';
import type { TextControlValue } from '../TextControls';
import { useProjectStore } from '../../../stores/projectStore';
import { DEFAULT_TEXT_DEFAULTS, useUiStore } from '../../../stores/uiStore';
import { useAppStore } from '../../../stores/appStore';
import { makeAppSettings, makeProject, makeProjectObject, makeTextObjectData } from '../../../test-utils/projectFixtures';
import { chooseOption } from '../../../test-utils/selectHelpers';
import i18n from '../../../i18n';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn((cmd: string) => (cmd === 'get_system_fonts' ? new Promise(() => {}) : Promise.resolve(null))),
}));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialProject = useProjectStore.getState();
const initialUi = useUiStore.getState();
const initialApp = useAppStore.getState();

afterEach(() => {
  cleanup();
  useProjectStore.setState(initialProject, true);
  useUiStore.setState(initialUi, true);
  useAppStore.setState(initialApp, true);
  localStorage.clear();
});

const BASE: TextControlValue = {
  ...DEFAULT_TEXT_DEFAULTS,
  font_size_mm: 10,
  alignment: 'left',
  alignment_v: 'top',
  max_width: null,
  squeeze: false,
  rtl: false,
};

interface Target {
  name: string;
  mount: (over?: Partial<TextControlValue>) => void;
  /** Every write so far, as the fields written. */
  writes: () => Array<Record<string, unknown>>;
}

function objectTarget(): Target {
  const updateObjectData = vi.fn().mockResolvedValue(true);
  return {
    name: 'selected text object',
    mount: (over = {}) => {
      const data = makeTextObjectData({ ...BASE, ...over });
      useProjectStore.setState({
        project: makeProject({ objects: [makeProjectObject({ id: 't1', data })] }),
        selectedObjectIds: ['t1'],
        updateObjectData,
      });
      render(<TextPropertiesPanel objectId="t1" data={data} />);
    },
    writes: () => updateObjectData.mock.calls.map((call) => {
      expect(call[0]).toBe('t1');
      return call[1] as Record<string, unknown>;
    }),
  };
}

function defaultsTarget(): Target {
  const updateTextDefaults = vi.fn();
  return {
    name: 'text tool defaults',
    mount: (over = {}) => {
      useUiStore.setState({ textDefaults: { ...BASE, ...over }, updateTextDefaults });
      render(<TextDefaultsSection />);
    },
    writes: () => updateTextDefaults.mock.calls.map((call) => call[0] as Record<string, unknown>),
  };
}

/** The latest write. */
const last = (writes: Array<Record<string, unknown>>) => writes[writes.length - 1];

/** A segment or toggle by name, whether it is a button or a radio. */
function control(name: string): HTMLElement {
  return screen.queryByRole('radio', { name }) ?? screen.getByRole('button', { name });
}

function commitNumber(label: string, value: string) {
  const input = screen.getByLabelText(label);
  fireEvent.change(input, { target: { value } });
  fireEvent.blur(input);
}

const inches = () => useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches' }) });

describe.each([['object', objectTarget], ['defaults', defaultsTarget]] as const)('text controls commit (%s)', (_kind, makeTarget) => {
  it('Point clears the box width and squeeze', () => {
    const target = makeTarget();
    target.mount({ max_width: 50, squeeze: true });
    fireEvent.click(control('Point'));
    expect(last(target.writes())).toMatchObject({ max_width: null, squeeze: false });
  });

  it('Box sets a box width from the font size', () => {
    const target = makeTarget();
    target.mount({ font_size_mm: 10 });
    fireEvent.click(control('Box'));
    expect(last(target.writes())).toMatchObject({ max_width: 60 });
  });

  it('Box width commits on blur in mm and in inches, and rejects a non-number', () => {
    const target = makeTarget();
    target.mount({ max_width: 40 });
    const input = screen.getByLabelText('Box width (mm)');
    fireEvent.change(input, { target: { value: '55' } });
    expect(target.writes()).toHaveLength(0);
    fireEvent.blur(input);
    expect(last(target.writes())).toMatchObject({ max_width: 55 });
    commitNumber('Box width (mm)', 'abc');
    expect(target.writes()).toHaveLength(1);
    cleanup();

    inches();
    const imperial = makeTarget();
    imperial.mount({ max_width: 40 });
    commitNumber('Box width (in)', '2');
    expect(last(imperial.writes())!.max_width).toBeCloseTo(50.8);
  });

  it('Squeeze to fit toggles squeeze', () => {
    const target = makeTarget();
    target.mount({ max_width: 40 });
    fireEvent.click(screen.getByRole('checkbox', { name: 'Squeeze to fit' }));
    expect(last(target.writes())).toMatchObject({ squeeze: true });
  });

  it('Size commits on blur in mm and in inches', () => {
    const target = makeTarget();
    target.mount();
    commitNumber('Size (mm)', '12');
    expect(last(target.writes())).toMatchObject({ font_size_mm: 12 });
    cleanup();

    inches();
    const imperial = makeTarget();
    imperial.mount();
    commitNumber('Size (in)', '1');
    expect(last(imperial.writes())!.font_size_mm).toBeCloseTo(25.4);
  });

  it('Bold and Italic from regular write both style fields', () => {
    const target = makeTarget();
    target.mount();
    fireEvent.click(control('Bold'));
    expect(last(target.writes())).toMatchObject({ bold: true, italic: false });
    fireEvent.click(control('Italic'));
    expect(last(target.writes())).toMatchObject({ bold: false, italic: true });
  });

  it('Uppercase, RTL and Weld toggle their fields', () => {
    const target = makeTarget();
    target.mount();
    fireEvent.click(screen.getByRole('checkbox', { name: 'Uppercase' }));
    expect(last(target.writes())).toMatchObject({ upper_case: true });
    fireEvent.click(screen.getByRole('checkbox', { name: 'RTL' }));
    expect(last(target.writes())).toMatchObject({ rtl: true });
    fireEvent.click(screen.getByRole('checkbox', { name: 'Weld' }));
    expect(last(target.writes())).toMatchObject({ welded: true });
  });

  it('Align and V Align write the alignment', () => {
    const target = makeTarget();
    target.mount();
    fireEvent.click(control('Center'));
    expect(last(target.writes())).toMatchObject({ alignment: 'center' });
    fireEvent.click(control('Right'));
    expect(last(target.writes())).toMatchObject({ alignment: 'right' });
    fireEvent.click(control('Middle'));
    expect(last(target.writes())).toMatchObject({ alignment_v: 'middle' });
    fireEvent.click(control('Bottom'));
    expect(last(target.writes())).toMatchObject({ alignment_v: 'bottom' });
  });

  it('arrow keys on Align change the alignment and do not reach the canvas nudge', () => {
    const target = makeTarget();
    target.mount();
    const windowKeys = vi.fn();
    window.addEventListener('keydown', windowKeys);
    try {
      fireEvent.keyDown(control('Center'), { key: 'ArrowRight' });
      expect(last(target.writes())).toMatchObject({ alignment: 'right' });
      expect(windowKeys).not.toHaveBeenCalled();
    } finally {
      window.removeEventListener('keydown', windowKeys);
    }
  });

  it('Tracking and Line spacing commit on blur in the display unit', () => {
    const target = makeTarget();
    target.mount();
    commitNumber('Tracking (mm)', '2');
    expect(last(target.writes())).toMatchObject({ h_spacing: 2 });
    commitNumber('Line spacing (mm)', '3');
    expect(last(target.writes())).toMatchObject({ v_spacing: 3 });
  });

  it('Line spacing is disabled for bent text', () => {
    const target = makeTarget();
    target.mount({ layout_mode: 'bend', bend_radius: 50 });
    expect(screen.getByLabelText('Line spacing (mm)')).toBeDisabled();
  });

  it('Shape writes the shape patch', async () => {
    const target = makeTarget();
    target.mount();
    await chooseOption('Shape', 'Bend');
    expect(last(target.writes())).toMatchObject({ layout_mode: 'bend', on_path: false, bend_radius: 50, transform_style: 'none' });
  });

  it('Bend: Baseline Offset, Bend Radius and Direction', () => {
    const target = makeTarget();
    target.mount({ layout_mode: 'bend', bend_radius: 50 });
    commitNumber('Baseline Offset (mm)', '4');
    expect(last(target.writes())).toMatchObject({ path_offset: 4 });
    commitNumber('Bend Radius (mm)', '30');
    expect(last(target.writes())).toMatchObject({ bend_radius: 30 });
    fireEvent.click(control('Reverse'));
    expect(last(target.writes())).toMatchObject({ bend_radius: -50 });
  });

  it('Envelope shapes: Strength and Direction write the curve', () => {
    const target = makeTarget();
    target.mount({ transform_style: 'wave', transform_curve: 40 });
    commitNumber('Strength', '60');
    expect(last(target.writes())).toMatchObject({ transform_curve: 60 });
    fireEvent.click(control('Reverse'));
    expect(last(target.writes())).toMatchObject({ transform_curve: -40 });
  });

  it('Circle: Arc Span, Circle Position, Circle Side and Distort', () => {
    const target = makeTarget();
    target.mount({ transform_style: 'circle', transform_curve: 50 });
    commitNumber('Arc Span', '90');
    expect(last(target.writes())).toHaveProperty('transform_curve');
    fireEvent.click(control('Bottom'));
    expect(last(target.writes())).toMatchObject({ circle_placement: 'bottom_outside' });
    fireEvent.click(control('Inside'));
    expect(last(target.writes())).toMatchObject({ circle_placement: 'top_inside' });
    fireEvent.click(screen.getByRole('checkbox', { name: 'Distort' }));
    expect(last(target.writes())).toMatchObject({ distort: true });
  });

  it('picking a font writes the family', async () => {
    const target = makeTarget();
    target.mount();
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Font: Arial' })); });
    fireEvent.click(screen.getByRole('button', { name: 'Helvetica' }));
    expect(last(target.writes())).toMatchObject({ font_family: 'Helvetica' });
  });
});

describe.each([['object', objectTarget], ['defaults', defaultsTarget]] as const)('text controls look and naming (%s)', (_kind, makeTarget) => {
  it('Bold and Italic are toggles with constant names that combine', () => {
    const target = makeTarget();
    target.mount({ bold: true, italic: false });
    const bold = screen.getByRole('button', { name: 'Bold' });
    const italic = screen.getByRole('button', { name: 'Italic' });
    expect(bold).toHaveAttribute('aria-pressed', 'true');
    expect(italic).toHaveAttribute('aria-pressed', 'false');
    expect(screen.getByRole('group', { name: 'Style' })).toContainElement(bold);
    fireEvent.click(italic);
    expect(last(target.writes())).toMatchObject({ bold: true, italic: true });
    fireEvent.click(bold);
    expect(last(target.writes())).toMatchObject({ bold: false, italic: false });
  });

  it('Mode, Align and V Align are the shared radio groups; icon options are named', () => {
    const target = makeTarget();
    target.mount();
    expect(screen.getByRole('radiogroup', { name: 'Mode' })).toBeInTheDocument();
    expect(screen.getByRole('radio', { name: 'Point' })).toHaveAttribute('aria-checked', 'true');
    const align = screen.getByRole('radiogroup', { name: 'Align' });
    expect(Array.from(align.querySelectorAll('[role="radio"]')).map((r) => r.getAttribute('aria-label'))).toEqual(['Left', 'Center', 'Right']);
    expect(screen.getByRole('radio', { name: 'Left' })).toHaveAttribute('aria-checked', 'true');
    const vAlign = screen.getByRole('radiogroup', { name: 'V Align' });
    expect(Array.from(vAlign.querySelectorAll('[role="radio"]')).map((r) => r.getAttribute('aria-label'))).toEqual(['Top', 'Middle', 'Bottom']);
  });

  it('Direction, Circle Position and Circle Side are radio groups', () => {
    const target = makeTarget();
    target.mount({ transform_style: 'circle', transform_curve: 50 });
    expect(screen.getByRole('radiogroup', { name: 'Circle Position' })).toBeInTheDocument();
    expect(screen.getByRole('radiogroup', { name: 'Circle Side' })).toBeInTheDocument();
    cleanup();
    const bent = makeTarget();
    bent.mount({ layout_mode: 'bend', bend_radius: -50 });
    expect(screen.getByRole('radiogroup', { name: 'Direction' })).toBeInTheDocument();
    expect(screen.getByRole('radio', { name: 'Reverse' })).toHaveAttribute('aria-checked', 'true');
  });

  it('re-picking the shown shape writes nothing', async () => {
    const target = makeTarget();
    target.mount();
    await chooseOption('Shape', 'Straight');
    expect(target.writes()).toHaveLength(0);
  });

  it('the box width field uses the box width key', () => {
    const target = makeTarget();
    target.mount({ max_width: 40 });
    expect(screen.getByLabelText(`${i18n.t('panels.text_properties.box_width')} (mm)`)).toBeInTheDocument();
    expect(i18n.t('panels.text_properties.box_width')).toBe('Box width');
  });

  it('no section heading is uppercase or accent coloured', () => {
    const target = makeTarget();
    target.mount();
    for (const heading of ['Typography', 'Alignment & spacing', 'Text type', 'Laser output', 'Advanced text shape']) {
      expect(screen.getByText(heading).className, heading).not.toMatch(/uppercase|text-bb-accent|text-\[/);
    }
  });
});

describe('font picker', () => {
  const openPicker = async () => {
    defaultsTarget().mount();
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Font: Arial' })); });
  };

  it('has a named search field and a named list of options', async () => {
    await openPicker();
    expect(screen.getByRole('combobox', { name: 'Search fonts' })).toBeInTheDocument();
    const list = screen.getByRole('listbox', { name: 'Font' });
    expect(list.querySelectorAll('[role="option"]').length).toBeGreaterThan(1);
    expect(list.className).not.toMatch(/\brounded\b/);
  });

  it('search filters, and shows an empty state when nothing matches', async () => {
    await openPicker();
    const search = screen.getByRole('combobox', { name: 'Search fonts' });
    fireEvent.change(search, { target: { value: 'helv' } });
    expect(screen.getAllByRole('option').map((o) => o.querySelector('button')!.textContent)).toEqual(['Helvetica']);
    fireEvent.change(search, { target: { value: 'zzzz-no-font' } });
    expect(screen.queryAllByRole('option')).toHaveLength(0);
    expect(screen.getByText('No fonts found').closest('.border-dashed')).not.toBeNull();
  });

  it('arrow keys and Enter pick a font; keys do not reach window shortcuts', async () => {
    const windowKeys = vi.fn();
    window.addEventListener('keydown', windowKeys);
    try {
      const target = defaultsTarget();
      target.mount();
      await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Font: Arial' })); });
      const search = screen.getByRole('combobox', { name: 'Search fonts' });
      fireEvent.keyDown(search, { key: 'v' });
      fireEvent.keyDown(search, { key: 'ArrowDown' });
      fireEvent.keyDown(search, { key: 'Enter' });
      expect(windowKeys).not.toHaveBeenCalled();
      expect(last(target.writes())).toMatchObject({ font_family: 'Helvetica' });
      expect(screen.queryByRole('listbox')).toBeNull();
    } finally {
      window.removeEventListener('keydown', windowKeys);
    }
  });

  it('Escape closes the picker only and returns focus to the trigger', async () => {
    const windowKeys = vi.fn();
    window.addEventListener('keydown', windowKeys);
    try {
      await openPicker();
      fireEvent.keyDown(screen.getByRole('combobox', { name: 'Search fonts' }), { key: 'Escape' });
      expect(screen.queryByRole('listbox')).toBeNull();
      expect(windowKeys).not.toHaveBeenCalled();
      expect(screen.getByRole('button', { name: 'Font: Arial' })).toHaveFocus();
    } finally {
      window.removeEventListener('keydown', windowKeys);
    }
  });

  it('the favourite star names the next action and carries no pressed state', async () => {
    await openPicker();
    const star = screen.getByRole('button', { name: 'Favorite font: Helvetica' });
    expect(star).not.toHaveAttribute('aria-pressed');
    fireEvent.click(star);
    expect(screen.getByRole('button', { name: 'Remove favorite: Helvetica' })).not.toHaveAttribute('aria-pressed');
    expect(JSON.parse(localStorage.getItem('beambench.favorite-fonts')!)).toEqual(['Helvetica']);
    expect(screen.getByText('Favorites')).toBeInTheDocument();
  });

  it('each font is previewed in its own face', async () => {
    await openPicker();
    const name = screen.getByRole('button', { name: 'Helvetica' }).querySelector('[style]') as HTMLElement;
    expect(name.style.fontFamily).toBe('Helvetica');
  });
});

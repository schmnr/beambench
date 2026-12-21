import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { useAppStore } from '../../../stores/appStore';
import { displayLineInterval, lineIntervalToMm } from '../../../utils/lengthUnits';
import { makeAppSettings, makeLayer, makeMachineProfile, makeRasterSettings } from '../../../test-utils/projectFixtures';
import type { PreviewData } from '../../../types/preview';
import { fillAngles } from '../../../utils/fillAngles';
import { markingRows, pinSource } from '../../../utils/marking';
import { MarkingSettings, MarkingSummary } from '../../machine/MarkingSummary';
import { FillAngles } from '../FillAngles';
import { chooseOptionByValueSync } from '../../../test-utils/selectHelpers';

const initialSettings = useAppStore.getState().settings;
afterEach(() => {
  cleanup();
  useAppStore.setState({ settings: initialSettings });
});

const profile = makeMachineProfile({
  speed_time_unit: 'seconds', firmware_type: 'bsl',
  galvo: { field_width_mm: 100, field_height_mm: 100, swap_xy: false, flip_x: false, flip_y: false,
    sources: [
      { id: 'blue', kind: 'diode', default_frequency_khz: 2 },
      { id: 'red', kind: 'fiber', default_frequency_khz: 30, pulse_widths_ns: [200, 100] },
    ] },
});

it('shows legacy crosshatch once, normalizes angles and counts passes per angle', () => {
  const raster = makeRasterSettings({ scan_angle: 315, crosshatch: true, passes: 3 });
  const onChange = vi.fn();
  render(<FillAngles raster={raster} onChange={onChange} />);
  expect(screen.getByText('315° / 45° · Total sweeps 6')).toBeDefined();
  expect(onChange).not.toHaveBeenCalled();
  chooseOptionByValueSync('Fill angles', 'single');
  expect(onChange).toHaveBeenCalledWith({ ...raster, crosshatch: false, angle_passes: 1 });
  expect(fillAngles({ ...raster, angle_passes: 3, angle_increment_deg: 60 })).toMatchObject({
    sequence: '315° / 15° / 75°', sweeps: 9,
  });
});

it('spreads additional angles evenly and keeps a custom increment when the count changes', () => {
  const raster = makeRasterSettings({ angle_passes: 2, angle_increment_deg: 90 });
  const onChange = vi.fn();
  const { rerender } = render(<FillAngles raster={raster} onChange={onChange} />);
  const update = (value: string) => {
    const count = screen.getByLabelText('Angle count');
    fireEvent.change(count, { target: { value } });
    fireEvent.blur(count);
  };
  update('7');
  expect(onChange).toHaveBeenLastCalledWith({ ...raster, angle_passes: 7, angle_increment_deg: 25.714, crosshatch: false });
  rerender(<FillAngles raster={onChange.mock.calls[0][0]} onChange={onChange} />);
  update('4');
  expect(onChange).toHaveBeenLastCalledWith({ ...raster, angle_passes: 4, angle_increment_deg: 45, crosshatch: false });
  rerender(<FillAngles raster={{ ...raster, angle_increment_deg: 17 }} onChange={onChange} />);
  update('5');
  expect(onChange).toHaveBeenLastCalledWith({ ...raster, angle_passes: 5, angle_increment_deg: 17, crosshatch: false });
});

it('offers a turn per round only where rounds exist, and saves degrees', () => {
  const raster = makeRasterSettings();
  const onChange = vi.fn();
  const field = () => screen.queryByTestId('fill-hatch-step') as HTMLInputElement | null;
  const hint = () => screen.queryByTestId('fill-hatch-step-hint');
  // A gantry laser has no rounds; a galvo layer left at one round has nothing to turn.
  const { rerender } = render(<FillAngles raster={raster} onChange={onChange} />);
  expect(field()).toBeNull();
  rerender(<FillAngles raster={raster} onChange={onChange} rounds={1} />);
  expect(field()).toBeNull();
  rerender(<FillAngles raster={raster} onChange={onChange} rounds={4} />);
  expect(screen.getByLabelText('Rotate per round (°)')).toHaveProperty('value', '0');
  expect(hint()).toBeNull();
  fireEvent.change(field()!, { target: { value: '45' } });
  fireEvent.blur(field()!);
  expect(onChange).toHaveBeenLastCalledWith({ ...raster, round_angle_step_deg: 45 });
  fireEvent.change(field()!, { target: { value: '300' } });
  fireEvent.blur(field()!);
  expect(onChange).toHaveBeenLastCalledWith({ ...raster, round_angle_step_deg: 180 });
  rerender(<FillAngles raster={{ ...raster, round_angle_step_deg: 45 }} onChange={onChange} rounds={4} />);
  expect(hint()?.textContent).toBe(
    "Turns this fill's hatch 45° further every round, so rounds cross instead of retracing.");
  // A saved turn stays visible without rounds, so it can be cleared.
  rerender(<FillAngles raster={{ ...raster, round_angle_step_deg: 45 }} onChange={onChange} rounds={1} />);
  expect(hint()?.textContent).toBe('Set Global passes above 1 to rotate the hatch.');
});

it('uses the first source for inherited settings and never substitutes an unknown source', () => {
  const entry = makeLayer().entries[0];
  expect(pinSource(entry, profile).galvo).toMatchObject({ source_id: 'blue', frequency_khz: 2 });
  expect(entry.galvo).toBeUndefined();
  const missing = { ...entry, galvo: { source_id: 'removed' } };
  expect(pinSource(missing, profile)).toBe(missing);
});

it('orders preview entries by first mark and lists only enabled output before Start', () => {
  const a = makeLayer({ id: 'a', name: 'Hidden', visible: false, speed_mm_min: 60000 });
  const b = makeLayer({ id: 'b', z_offset_mm: 1 });
  b.entries[0].galvo = { source_id: 'red', frequency_khz: 42 };
  const c = makeLayer({ id: 'c', enabled: false });
  const preview = { layers: [
    { layer_id: 'a', vector_paths: [{ sequence: 3 }, { sequence: 4 }], raster_regions: [] },
    { layer_id: 'b', vector_paths: [], raster_regions: [{ sequence: 1 }] },
  ] } as unknown as PreviewData;
  expect(markingRows([a, b, c], preview).map(row => row.layer.id)).toEqual(['b', 'a']);
  expect(markingRows([a, b, c], undefined, new Set(['b', 'c']))).toHaveLength(1);
  const view = render(<MarkingSummary profile={profile} layers={[a, b, c]} />);
  const text = screen.getByTestId('marking-summary').textContent;
  expect(text).toContain('1000 mm/sec');
  expect(text).toContain('42 kHz');
  expect(text).toContain('200 ns');
  expect(text).toContain('Hidden with Output on');
  expect(text).toContain('Use one Z offset');
  view.rerender(<MarkingSummary profile={profile} layers={[a, b, c]} g3FocusTest />);
  expect(screen.getByTestId('marking-summary').textContent).not.toContain('Use one Z offset');
});

it('shows Fill distances in inches and leaves saved pulse settings off gantry summaries', () => {
  useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches' }) });
  const entry = makeLayer({ operation: 'fill', z_offset_mm: -2.54,
    raster_settings: makeRasterSettings({ line_interval_mm: 0.254, crosshatch: true }) }).entries[0];
  entry.galvo = { source_id: 'red', frequency_khz: 30, pulse_width_ns: 100 };
  const { container } = render(<MarkingSettings profile={makeMachineProfile()} entry={entry} />);
  expect(container.textContent).toContain('0.01 in');
  expect(container.textContent).toContain('Z -0.1 in');
  expect(container.textContent).not.toMatch(/kHz| ns| mm/);
  expect(entry.galvo.frequency_khz).toBe(30);
});

it('uses the same clamped starting pass as the planner', () => {
  const entry = makeLayer({ operation: 'image', raster_settings: makeRasterSettings({
    mode: 'depth_map', depth_start_layer: 12, depth_layers: 5,
  }) }).entries[0];
  const { container } = render(<MarkingSettings profile={profile} entry={entry} />);
  expect(container.textContent).toContain('Passes 1');
});

it('keeps rounded inch endpoints inside the exact interval limits', () => {
  for (const mm of [0.01, 10]) {
    expect(lineIntervalToMm(displayLineInterval(mm, 'inches'), 'inches')).toBe(mm);
  }
  expect(lineIntervalToMm(0.01, 'inches')).toBeCloseTo(0.254);
});

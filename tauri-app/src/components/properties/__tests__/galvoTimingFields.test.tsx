/**
 * Timing on a galvo sub-layer: folded until opened, shows the machine's
 * values, stores nothing until a value really differs, and every edit keeps
 * the other galvo settings.
 */
import '@testing-library/jest-dom/vitest';
import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import '../../../i18n';
import { GalvoEntryControls } from '../GalvoEntryControls';
import { DEFAULT_GALVO_TIMING } from '../GalvoTimingFields';
import type { GalvoEntrySettings } from '../../../types/project';
import type { GalvoProfileSettings } from '../../../types/machine';

type ControlProps = Partial<Parameters<typeof GalvoEntryControls>[0]>;

function show(settings: GalvoEntrySettings | null, props: ControlProps = {}, open = true) {
  const onChange = vi.fn();
  render(<GalvoEntryControls settings={settings} onChange={onChange} timing speedTimeUnit="seconds" {...props} />);
  if (open) fireEvent.click(screen.getByRole('button', { name: /^Timing/ }));
  return onChange;
}

function commit(label: string, value: string) {
  const input = screen.getByLabelText(label);
  fireEvent.change(input, { target: { value } });
  fireEvent.blur(input);
}

describe('galvo timing controls', () => {
  it('is not offered unless asked for', () => {
    render(<GalvoEntryControls settings={null} onChange={vi.fn()} />);
    expect(screen.queryByRole('button', { name: /^Timing/ })).not.toBeInTheDocument();
  });

  it('starts folded and opens to the built-in values', () => {
    show({ source_id: 'fiber' }, {}, false);
    const heading = screen.getByRole('button', { name: 'Timing' });
    expect(heading).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByLabelText('Jump delay (µs)')).not.toBeInTheDocument();
    fireEvent.click(heading);
    expect(screen.getByLabelText('Jump speed (mm/sec)')).toHaveValue(2000);
    expect(screen.getByLabelText('Jump delay (µs)')).toHaveValue(8);
    expect(screen.getByLabelText('Long jump delay (µs)')).toHaveValue(200);
    expect(screen.getByLabelText('Long jump from (mm)')).toHaveValue(10);
    expect(screen.getByLabelText('Laser on delay (µs)')).toHaveValue(100);
    expect(screen.getByLabelText('Laser off delay (µs)')).toHaveValue(100);
    expect(screen.getByLabelText('Corner delay (µs)')).toHaveValue(100);
    // End delay does nothing per sub-layer on any controller, so it has no box.
    expect(screen.queryByLabelText(/End delay/)).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: "Use the machine's timing" })).not.toBeInTheDocument();
  });

  it('the first edit stores all eight values and keeps the rest of the settings', () => {
    const onChange = show({ source_id: 'fiber', frequency_khz: 45 });
    commit('Corner delay (µs)', '250');
    expect(onChange).toHaveBeenLastCalledWith({
      source_id: 'fiber',
      frequency_khz: 45,
      timing: { ...DEFAULT_GALVO_TIMING, polygon_delay_us: 250 },
    });
  });

  it('starts from the machine timing when the machine has its own', () => {
    const profile = { sources: [], timing: { jump_delay_long_us: 400 } } as unknown as GalvoProfileSettings;
    const onChange = show(null, { profile });
    expect(screen.getByLabelText('Long jump delay (µs)')).toHaveValue(400);
    commit('Laser off delay (µs)', '150');
    expect(onChange).toHaveBeenLastCalledWith({
      timing: { ...DEFAULT_GALVO_TIMING, jump_delay_long_us: 400, laser_off_delay_us: 150 },
    });
  });

  it('fills values missing from a saved timing with the built-in ones', () => {
    const onChange = show({ timing: { polygon_delay_us: 80 } });
    expect(screen.getByRole('button', { name: 'Timing (changed)' })).toBeInTheDocument();
    expect(screen.getByLabelText('Corner delay (µs)')).toHaveValue(80);
    expect(screen.getByLabelText('Jump delay (µs)')).toHaveValue(8);
    commit('Jump delay (µs)', '20');
    expect(onChange).toHaveBeenLastCalledWith({
      timing: { ...DEFAULT_GALVO_TIMING, polygon_delay_us: 80, jump_delay_short_us: 20 },
    });
  });

  it('stores nothing again once every value is back at the machine timing', () => {
    const onChange = show({ source_id: 'fiber', timing: { ...DEFAULT_GALVO_TIMING, polygon_delay_us: 80 } });
    commit('Corner delay (µs)', '100');
    expect(onChange).toHaveBeenLastCalledWith({ source_id: 'fiber', timing: null });
  });

  it('reset returns to the machine timing and keeps the rest', () => {
    const onChange = show({ source_id: 'fiber', timing: { ...DEFAULT_GALVO_TIMING, laser_on_delay_us: 300 } });
    fireEvent.click(screen.getByRole('button', { name: "Use the machine's timing" }));
    expect(onChange).toHaveBeenCalledWith({ source_id: 'fiber', timing: null });
  });

  it('stores whole microseconds and holds delays inside the limits', () => {
    const onChange = show(null);
    commit('Jump delay (µs)', '10.6');
    expect(onChange.mock.lastCall?.[0].timing.jump_delay_short_us).toBe(11);
    commit('Laser off delay (µs)', '99999');
    expect(onChange.mock.lastCall?.[0].timing.laser_off_delay_us).toBe(10000);
  });

  it('allows a laser on delay below zero only where the controller takes one', () => {
    const jcz = show(null);
    commit('Laser on delay (µs)', '-50');
    expect(jcz.mock.lastCall?.[0].timing.laser_on_delay_us).toBe(-50);
  });

  it('holds the laser on delay at zero or more on a controller that refuses less', () => {
    const bsl = show(null, { bsl: true });
    commit('Laser on delay (µs)', '-50');
    expect(bsl.mock.lastCall?.[0].timing.laser_on_delay_us).toBe(0);
  });

  it('edits jump speed in the app speed unit and stores mm/min', () => {
    const onChange = show(null);
    commit('Jump speed (mm/sec)', '4000');
    expect(onChange.mock.lastCall?.[0].timing.jump_speed_mm_min).toBe(240000);
    commit('Jump speed (mm/sec)', '1');
    expect(onChange.mock.lastCall?.[0].timing.jump_speed_mm_min).toBe(3000);
  });

  it('keeps a saved value outside the limits until that value itself is edited', () => {
    const saved = { ...DEFAULT_GALVO_TIMING, laser_on_delay_us: -50, jump_delay_long_us: 20000 };
    const onChange = show({ timing: saved }, { bsl: true });
    expect(screen.getByLabelText('Laser on delay (µs)')).toHaveValue(-50);
    expect(screen.getByLabelText('Long jump delay (µs)')).toHaveValue(20000);
    commit('Corner delay (µs)', '250');
    expect(onChange).toHaveBeenLastCalledWith({ timing: { ...saved, polygon_delay_us: 250 } });
  });

  it('holds jump speed at the exact upper limit in inch units', () => {
    const onChange = show(null, { displayUnit: 'inches', speedTimeUnit: 'seconds' });
    commit('Jump speed (in/sec)', '99999');
    expect(onChange.mock.lastCall?.[0].timing.jump_speed_mm_min).toBe(1200000);
    commit('Jump speed (in/sec)', '100');
    expect(onChange.mock.lastCall?.[0].timing.jump_speed_mm_min).toBeCloseTo(152400, 6);
  });

  it('shows inches when the app does and stores millimetres', () => {
    const onChange = show(null, { displayUnit: 'inches', speedTimeUnit: 'minutes' });
    expect(screen.getByLabelText('Jump speed (in/min)')).toBeInTheDocument();
    commit('Long jump from (in)', '1');
    expect(onChange.mock.lastCall?.[0].timing.jump_delay_long_distance_mm).toBeCloseTo(25.4, 6);
  });
});

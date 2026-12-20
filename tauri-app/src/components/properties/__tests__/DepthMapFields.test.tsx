import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { defaultDepthCleanup, DepthMapFields } from '../DepthMapFields';
import type { RasterSettings } from '../../../types/project';
import type { GalvoProfileSource } from '../../../types/machine';
import { makeRasterSettings } from '../../../test-utils/projectFixtures';
import { chooseOptionByValueSync } from '../../../test-utils/selectHelpers';

afterEach(cleanup);

function renderFields(
  overrides: Partial<RasterSettings> = {},
  options: { source?: GalvoProfileSource; displayUnit?: 'mm' | 'inches' } = {},
) {
  const onChange = vi.fn();
  render(
    <DepthMapFields
      settings={makeRasterSettings({ mode: 'depth_map', ...overrides })}
      source={options.source}
      displayUnit={options.displayUnit ?? 'mm'}
      speedTimeUnit="minutes"
      onChange={onChange}
    />,
  );
  return onChange;
}

function commit(label: string, value: string) {
  const input = screen.getByLabelText(label);
  fireEvent.change(input, { target: { value } });
  fireEvent.blur(input);
}

describe('DepthMapFields', () => {
  it('shows the defaults for a layer that has no depth settings yet', () => {
    renderFields();
    expect((screen.getByLabelText('Number of Passes') as HTMLInputElement).value).toBe('100');
    expect((screen.getByLabelText('Start at pass') as HTMLInputElement).value).toBe('1');
    expect((screen.getByLabelText('Angle Increment (°)') as HTMLInputElement).value).toBe('90');
    expect((screen.getByLabelText('Enable cleanup pass') as HTMLInputElement).checked).toBe(false);
    expect(screen.queryByLabelText('Clean after # of passes')).toBeNull();
  });

  it('clamps Number of Passes to 1000 and Start at pass to the pass count', () => {
    const onChange = renderFields({ depth_layers: 20 });
    commit('Number of Passes', '5000');
    expect(onChange).toHaveBeenLastCalledWith(expect.objectContaining({ depth_layers: 1000 }));
    commit('Start at pass', '50');
    expect(onChange).toHaveBeenLastCalledWith(expect.objectContaining({ depth_start_layer: 20 }));
  });

  it('pulls Start at pass down when the pass count drops below it', () => {
    const onChange = renderFields({ depth_layers: 100, depth_start_layer: 60 });
    commit('Number of Passes', '40');
    expect(onChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ depth_layers: 40, depth_start_layer: 40 }),
    );
  });

  it('writes cleanup defaults when cleanup is enabled and null when disabled', () => {
    const onChange = renderFields();
    fireEvent.click(screen.getByLabelText('Enable cleanup pass'));
    expect(onChange).toHaveBeenLastCalledWith(
      expect.objectContaining({
        depth_cleanup: {
          every_n_passes: 2,
          whole_image: false,
          speed_mm_min: 180000,
          power_percent: 25,
          frequency_khz: null,
          pulse_width_ns: null,
          line_interval_mm: 0.03,
        },
      }),
    );
    cleanup();

    const off = renderFields({
      depth_cleanup: {
        every_n_passes: 3,
        whole_image: true,
        speed_mm_min: 120000,
        power_percent: 10,
        line_interval_mm: 0.05,
      },
    });
    expect((screen.getByLabelText('Clean after # of passes') as HTMLInputElement).value).toBe('3');
    expect((screen.getByLabelText('Clean whole image') as HTMLInputElement).checked).toBe(true);
    fireEvent.click(screen.getByLabelText('Enable cleanup pass'));
    expect(off).toHaveBeenLastCalledWith(expect.objectContaining({ depth_cleanup: null }));
  });

  it('keeps cleanup values inside what the planner accepts', () => {
    const onChange = renderFields({
      depth_cleanup: {
        every_n_passes: 2,
        whole_image: false,
        speed_mm_min: 180000,
        power_percent: 25,
        line_interval_mm: 0.03,
      },
    });
    commit('Clean after # of passes', '0');
    expect(onChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ depth_cleanup: expect.objectContaining({ every_n_passes: 1 }) }),
    );
    commit('Cleanup power (%)', '0');
    expect(onChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ depth_cleanup: expect.objectContaining({ power_percent: 1 }) }),
    );
    commit('Cleanup speed (mm/min)', '90000');
    expect(onChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ depth_cleanup: expect.objectContaining({ speed_mm_min: 90000 }) }),
    );
    commit('Cleanup line interval (mm)', '0.05');
    expect(onChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ depth_cleanup: expect.objectContaining({ line_interval_mm: 0.05 }) }),
    );
  });

  it('shows the cleanup pulse width only for a source that lists pulse widths', () => {
    const cleanupSettings = {
      every_n_passes: 2,
      whole_image: false,
      speed_mm_min: 180000,
      power_percent: 25,
      line_interval_mm: 0.03,
    };
    renderFields({ depth_cleanup: cleanupSettings }, { source: { id: 'fiber', kind: 'fiber' } });
    expect(screen.queryByLabelText('Cleanup Q-Pulse Width (ns)')).toBeNull();
    cleanup();

    const onChange = renderFields(
      { depth_cleanup: cleanupSettings },
      {
        source: {
          id: 'mopa',
          kind: 'fiber',
          frequency_khz_min: 20,
          frequency_khz_max: 80,
          pulse_widths_ns: [100, 200],
        },
      },
    );
    chooseOptionByValueSync('Cleanup Q-Pulse Width (ns)', '200');
    expect(onChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ depth_cleanup: expect.objectContaining({ pulse_width_ns: 200 }) }),
    );
    // A frequency outside the source's range is pulled to its limit.
    commit('Cleanup frequency (kHz)', '500');
    expect(onChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ depth_cleanup: expect.objectContaining({ frequency_khz: 80 }) }),
    );
  });

  it('checks the inherited pulse width at the cleanup frequency without saving an override', () => {
    const onChange = vi.fn();
    const fields = (layerWidth: number) => (
      <DepthMapFields
        settings={makeRasterSettings({
          mode: 'depth_map', depth_cleanup: { ...defaultDepthCleanup(), frequency_khz: 1000 },
        })}
        source={{ id: 'fiber', kind: 'fiber', pulse_widths_ns: [10, 100] }}
        numericWidth={{ layerFrequency: 100, layerWidth }}
        displayUnit="mm"
        speedTimeUnit="seconds"
        onChange={onChange}
      />
    );
    const { rerender } = render(fields(1000));
    const width = screen.getByLabelText('Cleanup Q-Pulse Width (ns)') as HTMLInputElement;
    expect(width.value).toBe('');
    expect(width.getAttribute('aria-invalid')).toBe('true');
    expect(screen.getByRole('alert').textContent).toContain('999 ns');
    rerender(fields(999));
    expect(width.hasAttribute('aria-invalid')).toBe(false);
    expect(onChange).not.toHaveBeenCalled();
  });

  it('limits cleanup to the saved fiber timing and flags whole-image coverage', () => {
    const onChange = renderFields({
      depth_cleanup: { every_n_passes: 2, whole_image: true, speed_mm_min: 3000, power_percent: 20, line_interval_mm: 0.015 },
    }, { source: { id: 'fiber', kind: 'fiber', frequency_khz_max: 4000,
      g3_pen_pulses: { pulse_width_us: 2, mopa_width_ns: 100 } } });
    expect(screen.getByRole('status').textContent).toContain('white');
    commit('Cleanup frequency (kHz)', '600');
    expect(onChange).toHaveBeenCalledWith(expect.objectContaining({
      depth_cleanup: expect.objectContaining({ frequency_khz: 500 }),
    }));
  });

  it('goes back to the layer frequency when the cleanup frequency is emptied', () => {
    const onChange = renderFields({
      depth_cleanup: {
        every_n_passes: 2,
        whole_image: false,
        speed_mm_min: 180000,
        power_percent: 25,
        frequency_khz: 40,
        line_interval_mm: 0.03,
      },
    });
    expect((screen.getByLabelText('Cleanup frequency (kHz)') as HTMLInputElement).value).toBe('40');
    commit('Cleanup frequency (kHz)', '');
    expect(onChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ depth_cleanup: expect.objectContaining({ frequency_khz: null }) }),
    );
  });

  it('writes Negative Image and Angle Increment to the layer', () => {
    const onChange = renderFields();
    fireEvent.click(screen.getByLabelText('Negative Image'));
    expect(onChange).toHaveBeenLastCalledWith(expect.objectContaining({ invert: true }));
    commit('Angle Increment (°)', '45');
    expect(onChange).toHaveBeenLastCalledWith(expect.objectContaining({ angle_increment_deg: 45 }));
  });
});

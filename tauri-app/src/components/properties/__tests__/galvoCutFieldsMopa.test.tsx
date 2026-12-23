import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import '../../../i18n';
import { GalvoEntryControls } from '../GalvoEntryControls';
import type { GalvoProfileSettings } from '../../../types/machine';
import { acceptsPulseWidth, JCZ_MOPA_PRESET_WIDTHS_NS, maxPulseWidthNs, numericMopaWidth } from '../../../utils/galvoSource';

afterEach(cleanup);

function jczMopaProfile(pulseWidths: number[] = [...JCZ_MOPA_PRESET_WIDTHS_NS], adjustable = true): GalvoProfileSettings {
  return {
    field_width_mm: 110,
    field_height_mm: 110,
    swap_xy: false,
    flip_x: false,
    flip_y: false,
    sources: [
      {
        id: 'source-1',
        name: 'JPT MOPA',
        kind: 'fiber',
        max_power_percent: 100,
        frequency_khz_min: 1,
        frequency_khz_max: 4000,
        default_frequency_khz: 40,
        pulse_widths_ns: pulseWidths,
        adjustable_pulse_width: adjustable,
      },
    ],
  };
}

describe('Continuous MOPA Q-Pulse on JCZ', () => {
  it('validates arbitrary integer ns pulse widths against 1_000_000 / freq_khz', () => {
    const profile = jczMopaProfile();
    const source = profile.sources[0];
    expect(numericMopaWidth(profile, source)).toBe(true);
    expect(maxPulseWidthNs(2000, false)).toBe(499);
    expect(acceptsPulseWidth(profile, source, 37, 40)).toBe(true);
    expect(acceptsPulseWidth(profile, source, 350, 100)).toBe(true);
    expect(acceptsPulseWidth(profile, source, 499, 2000)).toBe(true);
    expect(acceptsPulseWidth(profile, source, 500, 2000)).toBe(false);
    expect(acceptsPulseWidth(profile, source, 0, 40)).toBe(false);

    // Discrete non-MOPA lists keep exact discrete validation.
    const discrete = jczMopaProfile([100, 200], false);
    expect(numericMopaWidth(discrete, discrete.sources[0])).toBe(false);
    expect(acceptsPulseWidth(discrete, discrete.sources[0], 100, 40)).toBe(true);
    expect(acceptsPulseWidth(discrete, discrete.sources[0], 150, 40)).toBe(false);
  });

  it('renders numeric MopaWidthInput for JCZ MOPA and rejects out-of-period values', () => {
    const onChange = vi.fn();
    const onWidthError = vi.fn();
    render(
      <GalvoEntryControls
        bsl={false}
        profile={jczMopaProfile()}
        settings={{ frequency_khz: 2000, pulse_width_ns: 100 }}
        onChange={onChange}
        onWidthError={onWidthError}
      />,
    );

    const widthInput = screen.getByLabelText('Q-Pulse Width (ns)') as HTMLInputElement;
    expect(widthInput.value).toBe('100');

    // Valid arbitrary non-preset width (37 ns) commits cleanly.
    fireEvent.change(widthInput, { target: { value: '37' } });
    fireEvent.blur(widthInput);
    expect(onChange).toHaveBeenCalledWith(expect.objectContaining({ pulse_width_ns: 37 }));

    // Value >= 1_000_000 / 2000 = 500 ns is flagged as out of range.
    fireEvent.change(widthInput, { target: { value: '500' } });
    expect(onWidthError).toHaveBeenLastCalledWith(expect.stringContaining('499'));
  });

  it('keeps discrete preset selector for JCZ profiles with custom fixed lists', () => {
    const onChange = vi.fn();
    render(
      <GalvoEntryControls
        bsl={false}
        profile={jczMopaProfile([100, 200], false)}
        settings={{ pulse_width_ns: 100 }}
        onChange={onChange}
      />,
    );

    // Discrete mode renders the Select button instead of a spinbutton input.
    expect(screen.queryByRole('spinbutton', { name: 'Q-Pulse Width (ns)' })).toBeNull();
  });
});

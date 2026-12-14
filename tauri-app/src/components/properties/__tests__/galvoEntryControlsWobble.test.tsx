/**
 * Wobble on a galvo line entry: off and hidden by default, Diameter and Step
 * appear only when it is on, and every edit keeps the other galvo settings.
 */
import '@testing-library/jest-dom/vitest';
import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import '../../../i18n';
import { GalvoEntryControls } from '../GalvoEntryControls';
import type { GalvoEntrySettings } from '../../../types/project';

function show(settings: GalvoEntrySettings | null, props: { wobble?: boolean; displayUnit?: 'mm' | 'inches' } = { wobble: true }) {
  const onChange = vi.fn();
  render(<GalvoEntryControls settings={settings} onChange={onChange} {...props} />);
  return onChange;
}

function commit(label: string, value: string) {
  const input = screen.getByLabelText(label);
  fireEvent.change(input, { target: { value } });
  fireEvent.blur(input);
}

describe('galvo wobble controls', () => {
  it('is not offered to entries that do not mark along a line', () => {
    show(null, {});
    expect(screen.queryByLabelText('Wobble')).not.toBeInTheDocument();
  });

  it('starts off, hides its values, and turns on with the starting values', () => {
    const onChange = show({ source_id: 'fiber', frequency_khz: 45 });
    expect(screen.getByLabelText('Wobble')).not.toBeChecked();
    expect(screen.queryByLabelText('Diameter (mm)')).not.toBeInTheDocument();
    expect(screen.queryByLabelText('Step (mm)')).not.toBeInTheDocument();
    fireEvent.click(screen.getByLabelText('Wobble'));
    expect(onChange).toHaveBeenCalledWith({
      source_id: 'fiber',
      frequency_khz: 45,
      wobble: { enabled: true, diameter_mm: 0.2, step_mm: 0.05 },
    });
  });

  it('edits Diameter and Step in millimetres and keeps the rest', () => {
    const onChange = show({ source_id: 'fiber', wobble: { enabled: true, diameter_mm: 0.3, step_mm: 0.04 } });
    expect(screen.getByLabelText('Diameter (mm)')).toHaveValue(0.3);
    expect(screen.getByLabelText('Step (mm)')).toHaveValue(0.04);
    commit('Diameter (mm)', '0.5');
    expect(onChange).toHaveBeenLastCalledWith({
      source_id: 'fiber',
      wobble: { enabled: true, diameter_mm: 0.5, step_mm: 0.04 },
    });
    commit('Step (mm)', '0.1');
    expect(onChange).toHaveBeenLastCalledWith({
      source_id: 'fiber',
      wobble: { enabled: true, diameter_mm: 0.3, step_mm: 0.1 },
    });
  });

  it('turning it off keeps the values for next time', () => {
    const onChange = show({ wobble: { enabled: true, diameter_mm: 0.3, step_mm: 0.04 } });
    fireEvent.click(screen.getByLabelText('Wobble'));
    expect(onChange).toHaveBeenCalledWith({ wobble: { enabled: false, diameter_mm: 0.3, step_mm: 0.04 } });
  });

  it('shows inches when the app does and stores millimetres', () => {
    const onChange = show({ wobble: { enabled: true, diameter_mm: 0.254, step_mm: 0.0508 } }, { wobble: true, displayUnit: 'inches' });
    expect(screen.getByLabelText('Diameter (in)')).toHaveValue(0.01);
    commit('Diameter (in)', '0.02');
    expect(onChange.mock.lastCall?.[0].wobble.diameter_mm).toBeCloseTo(0.508, 6);
  });

  it('says so when the circles will not overlap', () => {
    show({ wobble: { enabled: true, diameter_mm: 0.1, step_mm: 0.2 } });
    expect(screen.getByText('Step is larger than Diameter, so the circles will not overlap.')).toBeInTheDocument();
  });
});

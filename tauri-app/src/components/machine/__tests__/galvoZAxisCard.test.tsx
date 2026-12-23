import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { GalvoZAxisCard } from '../GalvoZAxisCard';
import { machineService } from '../../../services/machineService';
import type { GalvoZAxisConfig } from '../../../types/machine';

const zConfig: GalvoZAxisConfig = {
  enabled: true,
  steps_per_mm: 800,
  reverse: false,
  max_travel_mm: 20,
};

describe('GalvoZAxisCard', () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it('jogs up and down on JCZ and updates the offset readout', async () => {
    const moveSpy = vi
      .spyOn(machineService, 'moveGalvoZAxis')
      .mockResolvedValueOnce({ offset_mm: -1, completed: true })
      .mockResolvedValueOnce({ offset_mm: 0, completed: true });

    render(<GalvoZAxisCard zAxis={zConfig} downwardOnly={false} ready />);

    expect(screen.queryByTestId('galvo-z-downward-only-note')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Lower Z' }));
    await waitFor(() => expect(moveSpy).toHaveBeenCalledWith(-1));
    expect(screen.getByTestId('galvo-z-offset-readout').textContent).toContain('-1.00');

    fireEvent.click(screen.getByRole('button', { name: 'Raise Z' }));
    await waitFor(() => expect(moveSpy).toHaveBeenCalledWith(1));
    expect(screen.getByTestId('galvo-z-offset-readout').textContent).toContain('0.00');
  });

  it('hides Raise Z and shows the 20 mm downward-only note on non-G3 BSL', async () => {
    const moveSpy = vi
      .spyOn(machineService, 'moveGalvoZAxis')
      .mockResolvedValue({ offset_mm: null, completed: true });

    render(
      <GalvoZAxisCard
        zAxis={{ ...zConfig, max_travel_mm: 50 }}
        downwardOnly
        ready
      />,
    );

    expect(screen.queryByRole('button', { name: 'Raise Z' })).toBeNull();
    expect(screen.getByTestId('galvo-z-downward-only-note').textContent).toContain('20');

    fireEvent.click(screen.getByRole('button', { name: 'Lower Z' }));
    await waitFor(() => expect(moveSpy).toHaveBeenCalledWith(-1));
    expect(screen.getByTestId('galvo-z-offset-readout').textContent).toContain('-1.00');
  });

  it('displays backend travel-limit errors inline', async () => {
    vi.spyOn(machineService, 'moveGalvoZAxis').mockRejectedValue(
      new Error('Requested Z move exceeds max travel'),
    );
    render(<GalvoZAxisCard zAxis={zConfig} downwardOnly={false} ready />);
    fireEvent.click(screen.getByRole('button', { name: 'Lower Z' }));
    await waitFor(() =>
      expect(screen.getByTestId('galvo-z-error').textContent).toContain('exceeds max travel'),
    );
  });
});

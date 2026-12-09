import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { G3Autofocus } from '../G3Autofocus';
import { machineService } from '../../../services/machineService';

vi.mock('../../../services/machineService', () => ({ machineService: { autofocusG3: vi.fn() } }));
afterEach(() => { cleanup(); vi.clearAllMocks(); });

it('runs the chosen source once and reports the measured residual', async () => {
  vi.mocked(machineService.autofocusG3).mockResolvedValue({ moves: 2, travel_mm: 1, residual_mm: -0.12 });
  render(<G3Autofocus sources={[{ id: 'fiber' }, { id: 'diode', name: 'Blue diode' }]} ready />);
  const button = screen.getByRole('button', { name: 'Autofocus · Blue diode' });
  fireEvent.click(button);
  fireEvent.click(button);
  expect(machineService.autofocusG3).toHaveBeenCalledTimes(1);
  expect(machineService.autofocusG3).toHaveBeenCalledWith('diode');
  expect(await screen.findByText('Focus verified within 0.12 mm of the reference.')).toBeDefined();
});

it('keeps movement disabled when the controller is busy', () => {
  render(<G3Autofocus sources={[{ id: 'fiber' }]} ready={false} />);
  fireEvent.click(screen.getByRole('button', { name: 'Autofocus · fiber' }));
  expect(machineService.autofocusG3).not.toHaveBeenCalled();
});

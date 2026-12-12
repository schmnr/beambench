import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { G3Autofocus } from '../G3Autofocus';
import { machineService } from '../../../services/machineService';

vi.mock('../../../services/machineService', () => ({
  machineService: { centerG3Mirrors: vi.fn(), autofocusG3: vi.fn(), saveG3Focus: vi.fn(), g3FocusReference: vi.fn() },
}));
beforeEach(() => { vi.mocked(machineService.g3FocusReference).mockResolvedValue({ height_table: true, sources: ['fiber', 'diode'] }); });
afterEach(() => { cleanup(); vi.resetAllMocks(); });

it('runs the chosen source once and reports the measured residual', async () => {
  vi.mocked(machineService.autofocusG3).mockResolvedValue({ moves: 2, travel_mm: 1, residual_mm: -0.12, pilot_check: 'together' });
  render(<G3Autofocus sources={[{ id: 'fiber' }, { id: 'diode', name: 'Blue diode' }]} ready />);
  const button = screen.getByRole('button', { name: 'Autofocus · Blue diode' });
  await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
  fireEvent.click(button);
  fireEvent.click(button);
  expect(machineService.autofocusG3).toHaveBeenCalledTimes(1);
  expect(machineService.autofocusG3).toHaveBeenCalledWith('diode');
  expect(await screen.findByText('Blue diode is within 0.12 mm of the saved height. The dots appear to overlap.')).toBeDefined();
});

it.each(['separated', 'unconfirmed', undefined] as const)('warns on a height match with pilot check %s', async (pilot_check) => {
  vi.mocked(machineService.autofocusG3).mockResolvedValue({ moves: 1, travel_mm: 1, residual_mm: 0.09, pilot_check });
  render(<G3Autofocus sources={both} ready />);
  await waitFor(() => expect(autofocusButton('Fiber').disabled).toBe(false));
  fireEvent.click(autofocusButton('Fiber'));
  const warning = (await screen.findByRole('alert')).textContent;
  expect(warning).toContain('Fiber is within 0.09 mm of the saved height.');
  expect(warning).toContain(pilot_check === 'separated' ? 'The red and blue dots are apart.' : 'Could not confirm dot overlap.');
  expect(warning).toContain('Check focus manually before starting.');
  expect(machineService.saveG3Focus).not.toHaveBeenCalled();
});

it('keeps movement disabled when the controller is busy', () => {
  render(<G3Autofocus sources={[{ id: 'fiber' }]} ready={false} />);
  fireEvent.click(screen.getByRole('button', { name: 'Autofocus · fiber' }));
  expect(machineService.autofocusG3).not.toHaveBeenCalled();
});

const both = [{ id: 'fiber', name: 'Fiber' }, { id: 'diode', name: 'Blue diode' }];
const autofocusButton = (name: string) => screen.getByRole('button', { name: `Autofocus · ${name}` }) as HTMLButtonElement;
const saveButton = (name: string) => screen.getByRole('button', { name: `Save focus position · ${name}` }) as HTMLButtonElement;

it('offers autofocus only for a source with a saved focus position', async () => {
  vi.mocked(machineService.g3FocusReference).mockResolvedValue({ height_table: true, sources: ['fiber'] });
  render(<G3Autofocus sources={both} ready />);
  expect(await screen.findByText('Saved for: Fiber')).toBeDefined();
  expect(autofocusButton('Fiber').disabled).toBe(false);
  expect(autofocusButton('Blue diode').disabled).toBe(true);
  fireEvent.click(autofocusButton('Blue diode'));
  expect(machineService.autofocusG3).not.toHaveBeenCalled();
});

it('opens the save step when nothing is saved, saves one source and then offers its autofocus', async () => {
  vi.mocked(machineService.g3FocusReference).mockResolvedValue({ height_table: true, sources: [] });
  vi.mocked(machineService.saveG3Focus).mockResolvedValue({ height_table: true, sources: ['diode'] });
  const { container } = render(<G3Autofocus sources={both} ready />);
  expect(await screen.findByText('No focus position saved yet.')).toBeDefined();
  expect(container.querySelector('details')?.open).toBe(true);
  expect(autofocusButton('Blue diode').disabled).toBe(true);
  fireEvent.click(saveButton('Blue diode'));
  fireEvent.click(saveButton('Blue diode'));
  expect(await screen.findByText('Focus position saved for Blue diode.')).toBeDefined();
  expect(machineService.saveG3Focus).toHaveBeenCalledExactlyOnceWith('diode');
  expect(screen.getByText('Saved for: Blue diode')).toBeDefined();
  expect(autofocusButton('Blue diode').disabled).toBe(false);
  expect(autofocusButton('Fiber').disabled).toBe(true);
});

it('says what is missing when setup has not imported the height table', async () => {
  vi.mocked(machineService.g3FocusReference).mockResolvedValue({ height_table: false, sources: [] });
  render(<G3Autofocus sources={both} ready />);
  expect(await screen.findByText(/has no height table for this G3 yet/)).toBeDefined();
  expect(screen.queryByRole('button', { name: /Save focus position/ })).toBeNull();
});

it('shows why a save failed and keeps what was saved before', async () => {
  vi.mocked(machineService.g3FocusReference).mockResolvedValue({ height_table: true, sources: ['fiber'] });
  vi.mocked(machineService.saveG3Focus).mockRejectedValue('The camera does not show the focus spot on the workpiece.');
  render(<G3Autofocus sources={both} ready />);
  await screen.findByText('Saved for: Fiber');
  fireEvent.click(saveButton('Fiber'));
  expect(await screen.findByText('The camera does not show the focus spot on the workpiece.')).toBeDefined();
  expect(screen.getByText('Saved for: Fiber')).toBeDefined();
  expect(autofocusButton('Fiber').disabled).toBe(false);
});

it('explains an unreadable calibration and keeps focus and saving disabled', async () => {
  vi.mocked(machineService.g3FocusReference).mockRejectedValue('Select the G3 camera first.');
  render(<G3Autofocus sources={both} ready />);
  expect(await screen.findByText('Select the G3 camera first.')).toBeDefined();
  expect(autofocusButton('Fiber').disabled).toBe(true);
  expect(saveButton('Fiber').disabled).toBe(true);
});

it('centers only on request after idle and excludes focus and save during the move', async () => {
  let finish!: () => void;
  vi.mocked(machineService.centerG3Mirrors).mockImplementation(() => new Promise<void>(resolve => { finish = resolve; }));
  const ui = render(<G3Autofocus sources={both} ready={false} canCenter />);
  const center = screen.getByRole('button', { name: 'Center mirrors' });
  fireEvent.click(center);
  ui.rerender(<G3Autofocus sources={both} ready canCenter />);
  expect(machineService.centerG3Mirrors).not.toHaveBeenCalled();
  fireEvent.click(center);
  fireEvent.click(center);
  expect(machineService.centerG3Mirrors).toHaveBeenCalledTimes(1);
  expect(autofocusButton('Fiber').disabled).toBe(true);
  expect(saveButton('Fiber').disabled).toBe(true);
  finish();
  expect(await screen.findByText('Controller acknowledged the move. Check the dots before focusing.')).toBeDefined();
  expect(machineService.autofocusG3).not.toHaveBeenCalled();
  expect(machineService.saveG3Focus).not.toHaveBeenCalled();
});

it('reports a failed center request without claiming focus', async () => {
  vi.mocked(machineService.centerG3Mirrors).mockRejectedValue('Centering interrupted');
  render(<G3Autofocus sources={both} ready canCenter />);
  fireEvent.click(screen.getByRole('button', { name: 'Center mirrors' }));
  expect((await screen.findByRole('alert')).textContent).toBe('Centering interrupted');
  expect(machineService.centerG3Mirrors).toHaveBeenCalledTimes(1);
});

import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { BslAutofocus } from '../BslAutofocus';
import { machineService } from '../../../services/machineService';

vi.mock('../../../services/machineService', () => ({
  machineService: { centerBslMirrors: vi.fn(), autofocusBsl: vi.fn(), saveBslFocus: vi.fn(), confirmBslFocusController: vi.fn(), bslFocusReference: vi.fn() },
}));
beforeEach(() => { vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: true, sources: ['fiber', 'diode'] }); });
afterEach(() => { cleanup(); vi.resetAllMocks(); });

it('runs the chosen source once and reports the measured residual', async () => {
  vi.mocked(machineService.autofocusBsl).mockResolvedValue({ moves: 2, travel_mm: 1, residual_mm: -0.12, pilot_check: 'together' });
  render(<BslAutofocus sources={[{ id: 'fiber' }, { id: 'diode', name: 'Blue diode' }]} ready />);
  const button = screen.getByRole('button', { name: 'Autofocus · Blue diode' });
  await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
  fireEvent.click(button);
  fireEvent.click(button);
  expect(machineService.autofocusBsl).toHaveBeenCalledTimes(1);
  expect(machineService.autofocusBsl).toHaveBeenCalledWith('diode');
  expect(await screen.findByText('Blue diode is within 0.12 mm of the saved height. Check focus manually before starting.')).toBeDefined();
});

it.each(['separated', 'unconfirmed', undefined] as const)('reports a height match independently of pilot check %s', async (pilot_check) => {
  vi.mocked(machineService.autofocusBsl).mockResolvedValue({ moves: 1, travel_mm: 1, residual_mm: 0.09, pilot_check });
  render(<BslAutofocus sources={both} ready />);
  await waitFor(() => expect(autofocusButton('Fiber').disabled).toBe(false));
  fireEvent.click(autofocusButton('Fiber'));
  expect(await screen.findByText('Fiber is within 0.09 mm of the saved height. Check focus manually before starting.')).toBeDefined();
  expect(screen.queryByRole('alert')).toBeNull();
  expect(screen.queryByText(/must overlap/i)).toBeNull();
  expect(machineService.saveBslFocus).not.toHaveBeenCalled();
});

it('keeps movement disabled when the controller is busy', () => {
  render(<BslAutofocus sources={[{ id: 'fiber' }]} ready={false} />);
  fireEvent.click(screen.getByRole('button', { name: 'Autofocus · fiber' }));
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
});

const both = [{ id: 'fiber', name: 'Fiber' }, { id: 'diode', name: 'Blue diode' }];
const autofocusButton = (name: string) => screen.getByRole('button', { name: `Autofocus · ${name}` }) as HTMLButtonElement;
const saveButton = (name: string) => screen.getByRole('button', { name: `Save focus position · ${name}` }) as HTMLButtonElement;

it('offers autofocus only for a source with a saved focus position', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: true, sources: ['fiber'] });
  render(<BslAutofocus sources={both} ready />);
  expect(await screen.findByText('Saved for: Fiber')).toBeDefined();
  expect(autofocusButton('Fiber').disabled).toBe(false);
  expect(autofocusButton('Blue diode').disabled).toBe(true);
  fireEvent.click(autofocusButton('Blue diode'));
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
});

it('opens the save step when nothing is saved, saves one source and then offers its autofocus', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: true, sources: [] });
  vi.mocked(machineService.saveBslFocus).mockResolvedValue({ height_table: true, sources: ['diode'] });
  const { container } = render(<BslAutofocus sources={both} ready />);
  expect(await screen.findByText('No focus position saved yet.')).toBeDefined();
  expect(container.querySelector('details')?.open).toBe(true);
  expect(autofocusButton('Blue diode').disabled).toBe(true);
  fireEvent.click(saveButton('Blue diode'));
  fireEvent.click(saveButton('Blue diode'));
  expect(await screen.findByText('Focus position saved for Blue diode.')).toBeDefined();
  expect(machineService.saveBslFocus).toHaveBeenCalledExactlyOnceWith('diode');
  expect(screen.getByText('Saved for: Blue diode')).toBeDefined();
  expect(autofocusButton('Blue diode').disabled).toBe(false);
  expect(autofocusButton('Fiber').disabled).toBe(true);
});

it('says what is missing when setup has not imported the height table', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: false, sources: [] });
  render(<BslAutofocus sources={both} ready />);
  expect(await screen.findByText(/has no height table for this laser yet/)).toBeDefined();
  expect(screen.queryByRole('button', { name: /Save focus position/ })).toBeNull();
});

it('shows why a save failed and keeps what was saved before', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: true, sources: ['fiber'] });
  vi.mocked(machineService.saveBslFocus).mockRejectedValue('The camera does not show the focus spot on the workpiece.');
  render(<BslAutofocus sources={both} ready />);
  await screen.findByText('Saved for: Fiber');
  fireEvent.click(saveButton('Fiber'));
  expect(await screen.findByText('The camera does not show the focus spot on the workpiece.')).toBeDefined();
  expect(screen.getByText('Saved for: Fiber')).toBeDefined();
  expect(autofocusButton('Fiber').disabled).toBe(false);
});

it('explains an unreadable calibration and keeps focus and saving disabled', async () => {
  vi.mocked(machineService.bslFocusReference).mockRejectedValue("Select the laser's own camera first.");
  render(<BslAutofocus sources={both} ready />);
  expect(await screen.findByText("Select the laser's own camera first.")).toBeDefined();
  expect(autofocusButton('Fiber').disabled).toBe(true);
  expect(saveButton('Fiber').disabled).toBe(true);
});

it('centers only on request after idle and excludes focus and save during the move', async () => {
  let finish!: () => void;
  vi.mocked(machineService.centerBslMirrors).mockImplementation(() => new Promise<void>(resolve => { finish = resolve; }));
  const ui = render(<BslAutofocus sources={both} ready={false} canCenter />);
  const center = screen.getByRole('button', { name: 'Center mirrors' });
  fireEvent.click(center);
  ui.rerender(<BslAutofocus sources={both} ready canCenter />);
  expect(machineService.centerBslMirrors).not.toHaveBeenCalled();
  fireEvent.click(center);
  fireEvent.click(center);
  expect(machineService.centerBslMirrors).toHaveBeenCalledTimes(1);
  expect(autofocusButton('Fiber').disabled).toBe(true);
  expect(saveButton('Fiber').disabled).toBe(true);
  finish();
  expect(await screen.findByText('Controller acknowledged the move. Check the dots before focusing.')).toBeDefined();
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
  expect(machineService.saveBslFocus).not.toHaveBeenCalled();
});

it('reports a failed center request without claiming focus', async () => {
  vi.mocked(machineService.centerBslMirrors).mockRejectedValue('Centering interrupted');
  render(<BslAutofocus sources={both} ready canCenter />);
  fireEvent.click(screen.getByRole('button', { name: 'Center mirrors' }));
  expect((await screen.findByRole('alert')).textContent).toBe('Centering interrupted');
  expect(machineService.centerBslMirrors).toHaveBeenCalledTimes(1);
});

it('requires a separate confirmation for a moved controller and never starts motion on confirmation', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: true, sources: ['fiber', 'diode'], confirm_controller: 'connection' });
  vi.mocked(machineService.confirmBslFocusController).mockResolvedValue({ height_table: true, sources: ['fiber', 'diode'] });
  render(<BslAutofocus sources={both} ready />);
  const confirm = await screen.findByRole('button', { name: 'Confirm same laser' });
  expect(autofocusButton('Fiber').disabled).toBe(true);
  expect(autofocusButton('Blue diode').disabled).toBe(true);
  fireEvent.click(confirm);
  await waitFor(() => expect(autofocusButton('Fiber').disabled).toBe(false));
  expect(autofocusButton('Blue diode').disabled).toBe(false);
  expect(machineService.confirmBslFocusController).toHaveBeenCalledExactlyOnceWith('connection');
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
  expect(machineService.centerBslMirrors).not.toHaveBeenCalled();
  expect(machineService.saveBslFocus).not.toHaveBeenCalled();
});

it('does not offer confirmation or movement on a different controller', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: true, sources: ['fiber'], controller_mismatch: true });
  render(<BslAutofocus sources={both} ready />);
  await screen.findByText(/belong to another laser/);
  expect(screen.queryByRole('button', { name: 'Confirm same laser' })).toBeNull();
  expect(autofocusButton('Fiber').disabled).toBe(true);
});

it('shows the imported distance separately from saved camera heights without enabling a missing source', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({
    height_table: true, imported_distance_mm: 100.5, saved_heights_mm: { fiber: 131.13 }, sources: ['fiber'],
  });
  render(<BslAutofocus sources={both} ready />);
  expect(await screen.findByText('Imported focus distance · 100.5 mm')).toBeDefined();
  expect(screen.getByText('Fiber · saved camera height 131.13 mm')).toBeDefined();
  expect(screen.getByRole('alert').textContent).toContain('large difference');
  expect(autofocusButton('Blue diode').disabled).toBe(true);
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
});

it('allows a small difference between a calibrated camera reading and the imported distance', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({
    height_table: true, imported_distance_mm: 100, saved_heights_mm: { fiber: 99.5 }, sources: ['fiber'],
  });
  render(<BslAutofocus sources={both} ready />);
  expect(await screen.findByText('Fiber · saved camera height 99.5 mm')).toBeDefined();
  expect(screen.queryByRole('alert')).toBeNull();
  expect(autofocusButton('Fiber').disabled).toBe(false);
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
});

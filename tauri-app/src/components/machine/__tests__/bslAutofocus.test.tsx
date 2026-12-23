import '@testing-library/jest-dom/vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { makeLayer, makeProject, makeProjectObject } from '../../../test-utils/projectFixtures';
import type { GalvoProfileSource } from '../../../types/machine';
import { useMachineStore } from '../../../stores/machineStore';
import { chooseOptionByValue } from '../../../test-utils/selectHelpers';
import { BslFocusCard } from '../BslFocusCard';
import { BslAutofocus } from '../BslAutofocus';
import { machineService } from '../../../services/machineService';

vi.mock('../../../services/machineService', () => ({
  machineService: { readBslAxes: vi.fn(), stepBslLift: vi.fn(), autofocusBsl: vi.fn(), saveBslFocus: vi.fn(), confirmBslFocusController: vi.fn(), bslFocusReference: vi.fn() },
}));
beforeEach(() => { vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: true, sources: ['fiber', 'diode'] }); });
afterEach(() => { cleanup(); vi.resetAllMocks(); });

const entry = (id: string, source_id?: string) => ({
  ...makeLayer().entries[0], id, galvo: { source_id },
});
const job = (...ids: string[]) => makeProject({
  layers: [makeLayer({ entries: ids.map((id, i) => entry(String(i), id)) })],
});
const fiberJob = makeProject();
const diodeJob = job('diode');
const mixedJob = job('fiber', 'diode');

it('runs the chosen source once and reports the measured residual', async () => {
  vi.mocked(machineService.autofocusBsl).mockResolvedValue({ moves: 2, travel_mm: 1, residual_mm: -0.12, pilot_check: 'together' });
  render(<BslAutofocus project={diodeJob} sources={both} ready />);
  expect(screen.getAllByRole('button', { name: /^Autofocus/ })).toHaveLength(1);
  expect(screen.queryByRole('combobox')).toBeNull();
  const button = screen.getByRole('button', { name: 'Autofocus' });
  await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
  fireEvent.click(button);
  fireEvent.click(button);
  expect(machineService.autofocusBsl).toHaveBeenCalledTimes(1);
  expect(machineService.autofocusBsl).toHaveBeenCalledWith('diode');
  expect(await screen.findByText('Blue Diode is within 0.12 mm of the saved height. Check focus manually before starting.')).toBeDefined();
});

it.each(['separated', 'unconfirmed', undefined] as const)('reports a height match independently of pilot check %s', async (pilot_check) => {
  vi.mocked(machineService.autofocusBsl).mockResolvedValue({ moves: 1, travel_mm: 1, residual_mm: 0.09, pilot_check });
  render(<BslAutofocus sources={both} project={fiberJob} ready />);
  await waitFor(() => expect(autofocusButton().disabled).toBe(false));
  fireEvent.click(autofocusButton());
  expect(await screen.findByText('Fiber is within 0.09 mm of the saved height. Check focus manually before starting.')).toBeDefined();
  expect(screen.queryByRole('alert')).toBeNull();
  expect(screen.queryByText(/must overlap/i)).toBeNull();
  expect(saveButton('Fiber').closest('details')?.open).toBe(false);
  expect(machineService.saveBslFocus).not.toHaveBeenCalled();
});

it('keeps movement disabled when the controller is busy', () => {
  render(<BslAutofocus sources={[{ id: 'fiber', kind: 'fiber' }]} ready={false} />);
  fireEvent.click(screen.getByRole('button', { name: 'Autofocus' }));
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
});

const both: GalvoProfileSource[] = [
  { id: 'fiber', name: 'Fiber', kind: 'fiber' }, { id: 'diode', name: 'Blue diode', kind: 'diode' },
];
const autofocusButton = () => screen.getByRole('button', { name: 'Autofocus' }) as HTMLButtonElement;
const saveButton = (name: string) => screen.getByRole('button', { name: `Save focus position · ${name}` }) as HTMLButtonElement;

it('offers autofocus only for a source with a saved focus position', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: true, sources: ['fiber'] });
  const ui = render(<BslAutofocus sources={both} project={fiberJob} ready />);
  expect(await screen.findByText('Saved for: Fiber')).toBeDefined();
  expect(autofocusButton().disabled).toBe(false);
  expect(screen.queryByText(/No focus position saved yet/)).toBeNull();
  ui.rerender(<BslAutofocus sources={both} project={diodeJob} ready />);
  expect(screen.getByText('Blue Diode · No focus position saved yet.')).toBeDefined();
  expect(ui.container.querySelector('details')?.open).toBe(true);
  expect(autofocusButton().disabled).toBe(true);
  fireEvent.click(autofocusButton());
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
});

it('hides a failed focus result when switching to the other source', async () => {
  vi.mocked(machineService.autofocusBsl).mockRejectedValue('Focus interrupted');
  const ui = render(<BslAutofocus sources={both} project={fiberJob} ready />);
  await waitFor(() => expect(autofocusButton()).toBeEnabled());
  fireEvent.click(autofocusButton());
  await screen.findByText('Focus interrupted');
  ui.rerender(<BslAutofocus sources={both} project={diodeJob} ready />);
  expect(screen.queryByText('Focus interrupted')).toBeNull();
});

it('opens the save step when nothing is saved, saves one source and then offers its autofocus', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: true, sources: [] });
  vi.mocked(machineService.saveBslFocus).mockResolvedValue({ height_table: true, sources: ['diode'] });
  const { container } = render(<BslAutofocus sources={both} project={diodeJob} ready />);
  expect(await screen.findByText('No focus position saved yet.')).toBeDefined();
  expect(container.querySelector('details')?.open).toBe(true);
  expect(autofocusButton().disabled).toBe(true);
  fireEvent.click(saveButton('Blue Diode'));
  fireEvent.click(saveButton('Blue Diode'));
  expect(await screen.findByText('Focus position saved for Blue Diode.')).toBeDefined();
  expect(machineService.saveBslFocus).toHaveBeenCalledExactlyOnceWith('diode');
  expect(screen.getByText('Saved for: Blue Diode')).toBeDefined();
  expect(autofocusButton().disabled).toBe(false);
  expect(screen.getAllByRole('button', { name: /^Autofocus/ })).toHaveLength(1);
});

it('says what is missing when setup has not imported the height table', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: false, sources: [] });
  render(<BslAutofocus sources={both} project={fiberJob} ready />);
  expect(await screen.findByText(/has no height table for this laser yet/)).toBeDefined();
  expect(screen.queryByRole('button', { name: /Save focus position/ })).toBeNull();
});

it('shows why a save failed and keeps what was saved before', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: true, sources: ['fiber'] });
  vi.mocked(machineService.saveBslFocus).mockRejectedValue('The camera does not show the focus spot on the workpiece.');
  render(<BslAutofocus sources={both} project={fiberJob} ready />);
  await screen.findByText('Saved for: Fiber');
  fireEvent.click(saveButton('Fiber'));
  expect(await screen.findByText('The camera does not show the focus spot on the workpiece.')).toBeDefined();
  expect(screen.getByText('Saved for: Fiber')).toBeDefined();
  expect(autofocusButton().disabled).toBe(false);
});

it('explains an unreadable calibration and keeps focus and saving disabled', async () => {
  vi.mocked(machineService.bslFocusReference).mockRejectedValue("Select the laser's own camera first.");
  render(<BslAutofocus sources={both} project={fiberJob} ready />);
  expect(await screen.findByText("Select the laser's own camera first.")).toBeDefined();
  expect(autofocusButton().disabled).toBe(true);
  expect(screen.queryByRole('button', { name: /Save focus position/ })).toBeNull();
});

it('requires a separate confirmation for a moved controller and never starts motion on confirmation', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: true, sources: ['fiber', 'diode'], confirm_controller: 'connection' });
  vi.mocked(machineService.confirmBslFocusController).mockResolvedValue({ height_table: true, sources: ['fiber', 'diode'] });
  render(<BslAutofocus sources={both} project={fiberJob} ready />);
  const confirm = await screen.findByRole('button', { name: 'Confirm same laser' });
  expect(autofocusButton().disabled).toBe(true);
  fireEvent.click(confirm);
  await waitFor(() => expect(autofocusButton().disabled).toBe(false));
  expect(machineService.confirmBslFocusController).toHaveBeenCalledExactlyOnceWith('connection');
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
  expect(machineService.saveBslFocus).not.toHaveBeenCalled();
});

it('does not offer confirmation or movement on a different controller', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: true, sources: ['fiber'], controller_mismatch: true });
  render(<BslAutofocus sources={both} project={fiberJob} ready />);
  await screen.findByText(/belong to another laser/);
  expect(screen.queryByRole('button', { name: 'Confirm same laser' })).toBeNull();
  expect(autofocusButton().disabled).toBe(true);
});

it('shows the imported distance separately from saved camera heights without enabling a missing source', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({
    height_table: true, imported_distance_mm: 100.5, saved_heights_mm: { fiber: 131.13 }, sources: ['fiber'],
  });
  render(<BslAutofocus sources={both} project={diodeJob} ready />);
  expect(await screen.findByText('Imported focus distance · 100.5 mm')).toBeDefined();
  expect(screen.getByText('Fiber · saved camera height 131.13 mm')).toBeDefined();
  expect(screen.getByRole('alert').textContent).toContain('large difference');
  expect(autofocusButton().disabled).toBe(true);
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
});

it('allows a small difference between a calibrated camera reading and the imported distance', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({
    height_table: true, imported_distance_mm: 100, saved_heights_mm: { fiber: 99.5 }, sources: ['fiber'],
  });
  render(<BslAutofocus sources={both} project={fiberJob} ready />);
  expect(await screen.findByText('Fiber · saved camera height 99.5 mm')).toBeDefined();
  expect(screen.queryByRole('alert')).toBeNull();
  expect(autofocusButton().disabled).toBe(false);
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
});

it('uses fiber once for mixed output without a picker or changing the job', async () => {
  vi.mocked(machineService.autofocusBsl).mockResolvedValue({ moves: 0, travel_mm: 0, residual_mm: 0 });
  const ui = render(<BslAutofocus sources={both} project={mixedJob} ready />);
  await screen.findByText('Saved for: Fiber, Blue Diode');
  expect(screen.getByText(/This job uses both sources/)).toBeDefined();
  expect(screen.getAllByRole('button', { name: /^Autofocus/ })).toHaveLength(1);
  expect(screen.queryByRole('combobox')).toBeNull();
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
  fireEvent.click(autofocusButton());
  await screen.findByText(/Fiber is within/);
  expect(machineService.autofocusBsl).toHaveBeenCalledExactlyOnceWith('fiber');
  expect(machineService.saveBslFocus).not.toHaveBeenCalled();
  expect(mixedJob.layers[0].entries.map(e => e.galvo?.source_id)).toEqual(['fiber', 'diode']);
  ui.rerender(<BslAutofocus sources={both} project={diodeJob} ready />);
  expect(autofocusButton()).toBeEnabled();
  expect(screen.queryByText(/Fiber is within/)).toBeNull();
  expect(screen.queryByText(/This job uses both sources/)).toBeNull();
  expect(machineService.autofocusBsl).toHaveBeenCalledTimes(1);
});

it('identifies fiber by kind even when diode comes first in both profile and job', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: true, sources: ['blue', 'red'] });
  vi.mocked(machineService.autofocusBsl).mockResolvedValue({ moves: 0, travel_mm: 0, residual_mm: 0 });
  render(<BslAutofocus sources={[{ id: 'blue', kind: 'diode' }, { id: 'red', kind: 'fiber' }]}
    project={job('blue', 'red')} ready />);
  await waitFor(() => expect(autofocusButton()).toBeEnabled());
  fireEvent.click(autofocusButton());
  await screen.findByText(/red is within/);
  expect(machineService.autofocusBsl).toHaveBeenCalledExactlyOnceWith('red');
});

it('uses the profile default and skips empty layers, hidden objects, tools and muted output', async () => {
  const project = makeProject({
    layers: [
      makeLayer({ entries: [entry('inherited'), entry('alsoFiber', 'fiber'), { ...entry('off', 'diode'), output_enabled: false }] }),
      makeLayer({ id: 'empty', entries: [entry('empty', 'diode')] }),
      makeLayer({ id: 'hidden', entries: [entry('hidden', 'diode')] }),
      makeLayer({ id: 'tool', is_tool_layer: true, entries: [entry('tool', 'diode')] }),
      makeLayer({ id: 'off', enabled: false, entries: [entry('off', 'diode')] }),
    ],
    objects: [makeProjectObject(), ...['hidden', 'tool', 'off'].map(id =>
      makeProjectObject({ id, layer_id: id, visible: id !== 'hidden' }))],
  });
  render(<BslAutofocus sources={both} project={project} ready />);
  await waitFor(() => expect(autofocusButton()).toBeEnabled());
  expect(screen.queryByRole('combobox')).toBeNull();
  expect(screen.queryByText(/This job uses both sources/)).toBeNull();
});

it('never substitutes another source for an unknown job source', async () => {
  render(<BslAutofocus sources={both} project={job('diode', 'unknown')} ready />);
  await screen.findByText('Saved for: Fiber, Blue Diode');
  expect(screen.getByRole('alert')).toHaveTextContent('Unknown source');
  expect(screen.getByRole('button', { name: 'Autofocus' })).toBeDisabled();
  expect(screen.queryByRole('combobox')).toBeNull();
});

it('uses the profile default without artwork and keeps both manual saves available', async () => {
  render(<BslAutofocus sources={both} project={makeProject({ objects: [] })} ready />);
  await waitFor(() => expect(autofocusButton()).toBeEnabled());
  expect(screen.queryByText(/This job uses both sources/)).toBeNull();
  expect(screen.queryByRole('combobox')).toBeNull();
  expect(saveButton('Fiber')).toBeEnabled();
  expect(saveButton('Blue Diode')).toBeEnabled();
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
});

it('never substitutes a saved diode height for a missing mixed-job fiber height', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({ height_table: true, sources: ['diode'] });
  render(<BslAutofocus sources={both} project={mixedJob} ready />);
  await screen.findByText('Saved for: Blue Diode');
  expect(autofocusButton()).toBeDisabled();
  fireEvent.click(autofocusButton());
  expect(screen.queryByRole('combobox')).toBeNull();
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
});

it('saves a paired fiber reference on Mac only when explicitly selected', async () => {
  const platform = vi.spyOn(navigator, 'platform', 'get').mockReturnValue('MacIntel');
  try {
    vi.mocked(machineService.saveBslFocus).mockResolvedValue({ height_table: true, sources: ['fiber'] });
    render(<BslAutofocus sources={[{ id: 'fiber', kind: 'diode' }, { id: 'mopa', kind: 'fiber' }]} project={fiberJob} ready />);
    await screen.findByText(/Saved for/);
    fireEvent.click(screen.getByText('Focus position'));
    fireEvent.click(await screen.findByRole('button', { name: /Save fiber focus with paired images/ }));
    await waitFor(() => expect(machineService.saveBslFocus).toHaveBeenCalledExactlyOnceWith('mopa', true));
    expect(machineService.autofocusBsl).not.toHaveBeenCalled();
  } finally {
    platform.mockRestore();
  }
});

it.each([
  [fiberJob, 'fiber', 'Fiber'],
  [diodeJob, 'diode', 'Blue Diode'],
  [mixedJob, 'fiber', 'Fiber'],
] as const)('uses the factory distance without a save for job %#', async (project, id, label) => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({
    height_table: true, imported_distance_mm: 108.5, factory_sources: ['fiber', 'diode'], sources: [],
  });
  vi.mocked(machineService.autofocusBsl).mockResolvedValue({ moves: 0, travel_mm: 0, residual_mm: 0.12 });
  render(<BslAutofocus sources={both} project={project} ready />);
  await waitFor(() => expect(autofocusButton()).toBeEnabled());
  expect(screen.queryByText(/Imported focus distance/)).toBeNull();
  fireEvent.focus(autofocusButton());
  expect(await screen.findByRole('tooltip')).toHaveTextContent(`${label} · Imported focus distance · 108.5 mm`);
  fireEvent.blur(autofocusButton());
  expect(screen.queryByText(/No focus position saved|Save focus position|supplied software|^Focus position$|Center mirrors/)).toBeNull();
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
  fireEvent.click(autofocusButton());
  await waitFor(() => expect(machineService.autofocusBsl).toHaveBeenCalledExactlyOnceWith(id));
  expect(await screen.findByText(/within 0.12 mm of the imported distance/)).toBeDefined();
  expect(machineService.saveBslFocus).not.toHaveBeenCalled();
});

it('never substitutes an old save when factory setup is incomplete', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({
    height_table: true, factory_sources: [], sources: ['fiber'],
  });
  render(<BslAutofocus sources={both} project={fiberJob} ready />);
  expect(await screen.findByRole('alert')).toHaveTextContent(/Invalid focus distance/);
  expect(screen.queryByText('Try again')).toBeNull();
  expect(autofocusButton()).toBeDisabled();
  expect(screen.queryByText(/Save focus position/)).toBeNull();
});

it('retries only the focus read, without moving the lift or saving a position', async () => {
  const read = vi.mocked(machineService.bslFocusReference);
  read.mockRejectedValueOnce('Could not read focus parameters.').mockResolvedValue({
    height_table: true, imported_distance_mm: 96.8, factory_sources: ['fiber', 'diode'], sources: [],
  });
  const ui = render(<BslAutofocus sources={both} project={fiberJob} ready />);
  expect(await screen.findByRole('alert')).toHaveTextContent('Could not read focus parameters.');
  expect(autofocusButton()).toBeDisabled();
  expect(read).toHaveBeenCalledExactlyOnceWith(false);
  fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
  await waitFor(() => expect(autofocusButton()).toBeEnabled());
  expect(read).toHaveBeenLastCalledWith(true);
  expect(screen.queryByRole('alert')).toBeNull();
  ui.rerender(<BslAutofocus sources={both} project={fiberJob} ready={false} />);
  ui.rerender(<BslAutofocus sources={both} project={fiberJob} ready />);
  await waitFor(() => expect(read).toHaveBeenLastCalledWith(false));
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
  expect(machineService.saveBslFocus).not.toHaveBeenCalled();
});

it('checks a starting laser again by itself until autofocus is available', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const read = vi.mocked(machineService.bslFocusReference);
    const starting = new Error('[focus_starting] The laser is still starting up.');
    read.mockRejectedValueOnce(starting).mockRejectedValueOnce(starting).mockResolvedValue({
      height_table: true, imported_distance_mm: 96.8, factory_sources: ['fiber', 'diode'], sources: [],
    });
    render(<BslAutofocus sources={both} project={fiberJob} ready />);
    expect(await screen.findByText(/laser is starting up/i)).toHaveAttribute('role', 'status');
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByText('Try again')).toBeNull();
    expect(autofocusButton()).toBeDisabled();
    await act(() => vi.advanceTimersByTimeAsync(3100));
    expect(read).toHaveBeenCalledTimes(2);
    expect(screen.getByText(/laser is starting up/i)).toBeInTheDocument();
    await act(() => vi.advanceTimersByTimeAsync(3100));
    await waitFor(() => expect(autofocusButton()).toBeEnabled());
    expect(screen.queryByText(/laser is starting up/i)).toBeNull();
    await act(() => vi.advanceTimersByTimeAsync(10000));
    expect(read.mock.calls).toEqual([[false], [false], [false]]);
  } finally {
    vi.useRealTimers();
  }
});

it('stops checking a starting laser once the connection is gone', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const read = vi.mocked(machineService.bslFocusReference);
    read.mockRejectedValue(new Error('[focus_starting] The laser is still starting up.'));
    const ui = render(<BslAutofocus sources={both} project={fiberJob} ready />);
    await screen.findByText(/laser is starting up/i);
    ui.rerender(<BslAutofocus sources={both} project={fiberJob} ready={false} />);
    await act(() => vi.advanceTimersByTimeAsync(10000));
    expect(read).toHaveBeenCalledOnce();
  } finally {
    vi.useRealTimers();
  }
});

it('leaves autofocus disabled for an ineligible source even with a valid imported height', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({
    height_table: true, imported_distance_mm: 99, factory_sources: ['fiber'], sources: ['diode'],
  });
  render(<BslAutofocus sources={both} project={diodeJob} ready />);
  expect(await screen.findByRole('alert')).toHaveTextContent(/calibrated lift and a supported laser source/);
  expect(autofocusButton()).toBeDisabled();
});

function axesAt(pulses: number) {
  const axis = { position_word: 0, pulses_from_sdk_default: pulses, stopped: true,
    zero_signal: false, negative_limit_signal: false, positive_limit_signal: false };
  return { status_word: 257, configured_z_axis: 1, axes: [axis, axis] };
}

async function focusCardAtOneMm() {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({
    height_table: true, imported_distance_mm: 108.5, factory_sources: ['fiber', 'diode'], sources: [],
  });
  vi.mocked(machineService.autofocusBsl).mockResolvedValue({ moves: 2, travel_mm: 1, residual_mm: -0.08 });
  vi.mocked(machineService.readBslAxes).mockResolvedValue(axesAt(-6400));
  render(<BslFocusCard sources={[{ ...both[0], name: 'MOPA fiber (red)' }, both[1]]}
    ready zAxisIndex={1} liftHalfMmPulses={-3200} project={mixedJob} />);
  await waitFor(() => expect(autofocusButton()).toBeEnabled());
  const controls = autofocusButton().parentElement;
  expect(controls).toHaveClass('justify-center', 'flex-wrap');
  expect(controls).toContainElement(screen.getByRole('button', { name: 'Raise the lift' }));
  expect(autofocusButton()).not.toHaveClass('w-full');
  fireEvent.click(autofocusButton());
  await screen.findByText('Z +1.00 mm');
  expect(machineService.autofocusBsl).toHaveBeenCalledExactlyOnceWith('fiber');
  expect(screen.getByText(/Fiber Red is within 0.08 mm/)).toBeInTheDocument();
}

it('requires a fresh step selection if the calibration no longer supports the chosen step', async () => {
  const card = (scale: number) => <BslFocusCard ready sources={both} zAxisIndex={1} liftHalfMmPulses={scale} project={fiberJob} />;
  const { rerender } = render(card(-3200));
  await chooseOptionByValue('Step Size', '0.1');
  rerender(card(-1000));
  expect(screen.getByRole('button', { name: 'Raise the lift' })).toBeDisabled();
  expect(screen.getByRole('combobox', { name: 'Step Size' })).toHaveTextContent('—');
  await chooseOptionByValue('Step Size', '10');
  expect(screen.getByRole('button', { name: 'Raise the lift' })).toBeEnabled();
  rerender(card(-8000));
  expect(screen.queryByRole('button', { name: 'Raise the lift' })).toBeNull();
  expect(machineService.stepBslLift).not.toHaveBeenCalled();
});

it('keeps the lift step on the two manual controls, separate from autofocus', async () => {
  vi.mocked(machineService.stepBslLift).mockResolvedValueOnce(axesAt(3200));
  const card = <BslFocusCard ready sources={both} zAxisIndex={1} liftHalfMmPulses={3200} project={fiberJob} />;
  const first = render(card);
  const step = () => screen.getByRole('combobox', { name: 'Step Size' });
  expect(step()).toHaveTextContent('10 mm');
  expect(screen.queryByText(/mm per press/)).toBeNull();
  await chooseOptionByValue('Step Size', '0.5');
  expect(machineService.stepBslLift).not.toHaveBeenCalled();
  first.unmount();
  const second = render(card);
  expect(step()).toHaveTextContent('0.5 mm');
  for (const verb of ['Raise', 'Lower']) {
    const control = screen.getByRole('button', { name: `${verb} the lift` });
    fireEvent.focus(control);
    expect(await screen.findByRole('tooltip')).toHaveTextContent(`${verb} the lift · 0.5 mm per press`);
    fireEvent.blur(control);
  }
  fireEvent.click(screen.getByRole('button', { name: 'Raise the lift' }));
  expect(step()).toBeDisabled();
  await screen.findByText('Z +0.50 mm');
  expect(machineService.stepBslLift).toHaveBeenCalledExactlyOnceWith(true, 0.5);
  second.unmount();
  useMachineStore.setState({ connectedPort: 'new-session' });
  expect(useMachineStore.getState().bslLiftStepMm).toBe(10);
  useMachineStore.setState({ connectedPort: null });
  expect(machineService.autofocusBsl).not.toHaveBeenCalled();
});

it.each(['Raise', 'Lower'])('clears the focus result as soon as %s is requested, even if the step fails', async direction => {
  await focusCardAtOneMm();
  vi.mocked(machineService.stepBslLift).mockRejectedValue(new Error('Lift disconnected'));
  fireEvent.click(screen.getByRole('button', { name: direction + ' the lift' }));
  expect(screen.queryByText(/is within/)).toBeNull();
  await screen.findByText('Lift disconnected');
  expect(screen.queryByText(/is within/)).toBeNull();
});

it('retains focus on an unchanged read and invalidates it permanently on an external move', async () => {
  await focusCardAtOneMm();
  const refresh = screen.getByRole('button', { name: 'Read lift position' });
  fireEvent.click(refresh);
  await waitFor(() => expect(refresh).toBeEnabled());
  expect(screen.getByText(/Fiber Red is within/)).toBeInTheDocument();
  vi.mocked(machineService.readBslAxes).mockResolvedValueOnce(axesAt(-3200));
  fireEvent.click(refresh);
  await screen.findByText('Z +0.50 mm');
  expect(screen.queryByText(/is within/)).toBeNull();
  fireEvent.click(refresh);
  await screen.findByText('Z +1.00 mm');
  expect(screen.queryByText(/is within/)).toBeNull();
});

it('offers setup for a missing table and does not repeat an ineffective USB read', async () => {
  const setup = vi.fn();
  vi.mocked(machineService.bslFocusReference).mockRejectedValueOnce('[focus_table_missing] Missing');
  render(<BslAutofocus sources={both} project={fiberJob} ready onSetup={setup} />);
  expect(await screen.findByRole('alert')).toHaveTextContent(/no height table/);
  expect(screen.queryByText('Try again')).toBeNull();
  fireEvent.click(screen.getByText('Set up this laser'));
  expect(setup).toHaveBeenCalledOnce();
  expect(autofocusButton()).toBeDisabled();
});

it('explains why a diode with a separate distance requires manual focus', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({
    height_table: true, imported_distance_mm: 99, factory_sources: ['fiber'], sources: [], separate_diode_focus: true,
  });
  render(<BslAutofocus sources={both} project={diodeJob} ready />);
  expect(await screen.findByRole('alert')).toHaveTextContent(/diode manually/);
  expect(screen.queryByText('Try again')).toBeNull();
  expect(autofocusButton()).toBeDisabled();
});

it('shows an in-progress retry and keeps autofocus unavailable', async () => {
  vi.mocked(machineService.bslFocusReference).mockRejectedValueOnce('USB busy')
    .mockReturnValueOnce(new Promise(() => {}));
  render(<BslAutofocus sources={both} project={fiberJob} ready />);
  fireEvent.click(await screen.findByText('Try again'));
  expect(await screen.findByText(/Reading your laser/)).toBeInTheDocument();
  expect(screen.queryByText('Try again')).toBeNull();
  expect(autofocusButton()).toBeDisabled();
});

it.each([
  ['focus_table_mismatch', /Check the selected laser profile/],
  ['focus_rotary', /Turn off rotary mode/],
  ['focus_multiple', /Connect only the selected laser/],
  ['focus_invalid_distance', /Invalid focus distance/],
] as const)('explains %s without offering another read', async (code, message) => {
  vi.mocked(machineService.bslFocusReference).mockRejectedValueOnce(new Error(`[${code}] Details`));
  render(<BslAutofocus sources={both} project={fiberJob} ready />);
  expect(await screen.findByRole('alert')).toHaveTextContent(message);
  expect(screen.queryByText('Try again')).toBeNull();
  expect(autofocusButton()).toBeDisabled();
});

it('keeps the G3 counter out of the height readout even after a confirmed step', async () => {
  vi.mocked(machineService.bslFocusReference).mockResolvedValue({
    height_table: true, imported_distance_mm: 92.04, factory_sources: ['fiber', 'diode'], sources: [],
  });
  vi.mocked(machineService.stepBslLift).mockResolvedValue(axesAt(1831352));
  render(<BslFocusCard cameraHeight sources={both} ready zAxisIndex={1} liftHalfMmPulses={-3200} />);
  await waitFor(() => expect(autofocusButton()).toBeEnabled());
  expect(screen.queryByRole('button', { name: 'Read lift position' })).toBeNull();
  const down = screen.getByRole('button', { name: 'Lower the lift' });
  fireEvent.click(down);
  await waitFor(() => expect(down).toBeEnabled());
  expect(machineService.stepBslLift).toHaveBeenCalledOnce();
  expect(screen.queryByText(/^Z /)).toBeNull();
});

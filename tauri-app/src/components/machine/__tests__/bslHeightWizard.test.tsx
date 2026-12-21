import '@testing-library/jest-dom/vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { machineService } from '../../../services/machineService';
import { useMachineStore } from '../../../stores/machineStore';
import { BslHeightWizard } from '../BslHeightWizard';
import { BslAutofocus } from '../BslAutofocus';
import type { HeightResult } from '../../../types/machine';

const profileId = 'test';
const button = (name: string) => screen.getByRole('button', { name });
const click = (name: string) => fireEvent.click(button(name));
const before = useMachineStore.getState();
beforeEach(() => {
  vi.spyOn(window.navigator, 'platform', 'get').mockReturnValue('MacIntel');
  useMachineStore.setState({ activeProfileId: profileId, emergencyStop: vi.fn() });
  vi.spyOn(machineService, 'bslFocusReference').mockResolvedValue({
    height_table: true, sources: [], factory_sources: ['fiber'], imported_distance_mm: 90, local_height: true,
  });
  vi.spyOn(machineService, 'bslHeightAction').mockResolvedValueOnce({ kind: 'status', local: true });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useMachineStore.setState(before);
});

async function open() {
  render(<BslHeightWizard profileId={profileId} ready />);
  click('Calibrate height');
  await waitFor(() => expect(button('Start scan')).toBeEnabled());
  expect(machineService.bslHeightAction).toHaveBeenCalledExactlyOnceWith(profileId, { kind: 'status' });
  vi.mocked(machineService.bslHeightAction).mockClear();
}

it('measures without requesting motion and removes a stale reading after a jog', async () => {
  vi.mocked(machineService.bslHeightAction).mockReset().mockResolvedValue({ kind: 'measured', height_mm: 90.22 });
  const move = vi.spyOn(machineService, 'stepBslLift');
  const focus = vi.spyOn(machineService, 'autofocusBsl');
  const card = (revision: number) => <BslAutofocus ready liftRevision={revision}
    sources={[{ id: 'fiber', kind: 'fiber', name: 'Fiber' }]} />;
  const view = render(card(1));
  fireEvent.click(await screen.findByRole('button', { name: 'Measure height' }));
  expect(await screen.findByText('Camera height · 90.22 mm')).toBeVisible();
  expect(machineService.bslHeightAction).toHaveBeenCalledWith(profileId, { kind: 'measure' });
  expect(move).not.toHaveBeenCalled();
  expect(focus).not.toHaveBeenCalled();
  view.rerender(card(2));
  expect(screen.queryByText(/90.22/)).toBeNull();
});

it('waits for an explicit scan and ruler confirmation before saving the draft', async () => {
  vi.mocked(machineService.bslHeightAction).mockResolvedValueOnce({ kind: 'scanned', draft: 'token', points: 100 })
    .mockResolvedValueOnce({ kind: 'saved', height_mm: 91.12 });
  await open();
  expect(machineService.bslHeightAction).not.toHaveBeenCalled();
  click('Start scan');
  await screen.findByRole('button', { name: 'Save focus position' });
  expect(machineService.bslHeightAction).toHaveBeenCalledTimes(1);
  click('Save focus position');
  expect(await screen.findByText('Camera height · 91.12 mm')).toBeVisible();
  expect(machineService.bslHeightAction).toHaveBeenLastCalledWith(profileId, { kind: 'save', draft: 'token' }, expect.any(Function));
});

it('requires confirmation to remove the local curve', async () => {
  vi.mocked(machineService.bslHeightAction).mockResolvedValue({ kind: 'restored' });
  await open();
  click('Restore factory calibration');
  expect(machineService.bslHeightAction).not.toHaveBeenCalled();
  click('Restore factory calibration');
  expect(await screen.findByText('Factory calibration restored.')).toBeVisible();
  expect(machineService.bslHeightAction).toHaveBeenCalledWith(profileId, { kind: 'restore' }, expect.any(Function));
});

it('keeps stop available during the scan and never saves on failure', async () => {
  let fail!: (error: Error) => void;
  vi.mocked(machineService.bslHeightAction).mockImplementation((_profile, _action, report) => {
    report?.({ completed: 7, total: 99 });
    return new Promise<HeightResult>((_, reject) => { fail = reject; });
  });
  await open();
  click('Start scan');
  expect(await screen.findByRole('progressbar')).toHaveAttribute('value', '7');
  click('Stop');
  expect(useMachineStore.getState().emergencyStop).toHaveBeenCalledOnce();
  fail(new Error('Scan stopped'));
  await screen.findByRole('alert');
  expect(machineService.bslHeightAction).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole('button', { name: 'Save focus position' })).toBeNull();
});

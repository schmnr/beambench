import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { BslWorkLight, nearestWorkLightLevel, resetBslWorkLightSync } from '../BslWorkLight';
import { machineService } from '../../../services/machineService';
import '../../../i18n';

beforeEach(() => {
  localStorage.clear();
  resetBslWorkLightSync();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  localStorage.clear();
  resetBslWorkLightSync();
});

it('maps slider percentages cleanly onto the observed hardware presets', () => {
  expect(nearestWorkLightLevel(0)).toBe(8);
  expect(nearestWorkLightLevel(21)).toBe(23);
  expect(nearestWorkLightLevel(44)).toBe(40);
  expect(nearestWorkLightLevel(100)).toBe(80);
});

it('syncs the saved state on connect, adjusts brightness with a slider, and remembers it across toggles and reconnects', async () => {
  vi.spyOn(machineService, 'bslStatusAvailable').mockResolvedValue(true);
  vi.spyOn(machineService, 'bslWorkLightConfigured').mockResolvedValue(true);
  const send = vi.spyOn(machineService, 'setBslWorkLight').mockResolvedValue(undefined);

  const view = render(<BslWorkLight profileId="g3" connected ready adjustable syncOnConnect />);

  const toggle = await screen.findByRole('switch', { name: 'Camera work light' });
  const slider = screen.getByRole('slider', { name: 'Brightness' }) as HTMLInputElement;
  expect(screen.queryByRole('combobox')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Apply' })).toBeNull();

  // Connects with the saved default (Off) and syncs the controller once.
  await waitFor(() => expect(send).toHaveBeenCalledExactlyOnceWith('off'));
  expect(toggle.getAttribute('aria-checked')).toBe('false');

  // Dragging the slider turns the light on at the nearest preset without an Apply button.
  fireEvent.change(slider, { target: { value: '44' } });
  await waitFor(() => expect(send).toHaveBeenLastCalledWith('level40'));
  expect(toggle.getAttribute('aria-checked')).toBe('true');

  // Dragging within the same hardware preset does not spam duplicate USB traffic.
  fireEvent.change(slider, { target: { value: '45' } });
  expect(send).toHaveBeenCalledTimes(2);

  // Turning off and back on restores the saved brightness rather than resetting to 23.
  fireEvent.click(toggle);
  await waitFor(() => expect(send).toHaveBeenLastCalledWith('off'));
  expect(toggle.getAttribute('aria-checked')).toBe('false');

  fireEvent.click(toggle);
  await waitFor(() => expect(send).toHaveBeenLastCalledWith('level40'));
  expect(toggle.getAttribute('aria-checked')).toBe('true');

  // Switching panels (unmount/remount while still connected) keeps state without re-sending.
  const callsBeforeRemount = send.mock.calls.length;
  view.unmount();
  const remounted = render(<BslWorkLight profileId="g3" connected ready adjustable syncOnConnect />);
  await screen.findByRole('switch', { name: 'Camera work light' });
  expect(send).toHaveBeenCalledTimes(callsBeforeRemount);

  // Disconnecting and reconnecting syncs the saved state (On at saved brightness) again.
  remounted.rerender(<BslWorkLight profileId="g3" connected={false} ready={false} adjustable syncOnConnect />);
  remounted.rerender(<BslWorkLight profileId="g3" connected ready adjustable syncOnConnect />);
  await waitFor(() => expect(send).toHaveBeenCalledTimes(callsBeforeRemount + 1));
  expect(send).toHaveBeenLastCalledWith('level40');
});

it('coalesces rapid slider changes while a USB command is in flight', async () => {
  vi.spyOn(machineService, 'bslStatusAvailable').mockResolvedValue(true);
  vi.spyOn(machineService, 'bslWorkLightConfigured').mockResolvedValue(true);
  const resolvers: Array<() => void> = [];
  const send = vi.spyOn(machineService, 'setBslWorkLight').mockImplementation(
    () => new Promise<void>((resolve) => { resolvers.push(resolve); }),
  );

  render(<BslWorkLight profileId="g3" connected ready adjustable />);
  const slider = await screen.findByRole('slider', { name: 'Brightness' });

  fireEvent.change(slider, { target: { value: '31' } }); // level30 (starts in flight)
  fireEvent.change(slider, { target: { value: '58' } }); // level50 (queued)
  fireEvent.change(slider, { target: { value: '100' } }); // level80 (replaces queued)

  expect(send).toHaveBeenCalledExactlyOnceWith('level30');
  resolvers.shift()?.();
  await waitFor(() => expect(send).toHaveBeenCalledTimes(2));
  expect(send).toHaveBeenLastCalledWith('level80');
  resolvers.shift()?.();
});

it('disables controls while busy, hides the slider when not adjustable, and skips auto-sync when disabled', async () => {
  vi.spyOn(machineService, 'bslStatusAvailable').mockResolvedValue(true);
  vi.spyOn(machineService, 'bslWorkLightConfigured').mockResolvedValue(true);
  const send = vi.spyOn(machineService, 'setBslWorkLight').mockResolvedValue(undefined);

  const view = render(<BslWorkLight profileId="other" connected ready={false} adjustable />);
  const toggle = await screen.findByRole('switch', { name: 'Camera work light' }) as HTMLButtonElement;
  const slider = screen.getByRole('slider', { name: 'Brightness' }) as HTMLInputElement;
  expect(toggle.disabled).toBe(true);
  expect(slider.disabled).toBe(true);
  expect(send).not.toHaveBeenCalled();

  view.rerender(<BslWorkLight profileId="other" connected ready adjustable={false} syncOnConnect={false} />);
  expect(screen.queryByRole('slider')).toBeNull();
  expect(send).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole('switch', { name: 'Camera work light' }));
  await waitFor(() => expect(send).toHaveBeenCalledExactlyOnceWith('on'));
});

it('reverts the switch and reports an error if changing the light fails', async () => {
  vi.spyOn(machineService, 'bslStatusAvailable').mockResolvedValue(true);
  vi.spyOn(machineService, 'bslWorkLightConfigured').mockResolvedValue(true);
  vi.spyOn(machineService, 'setBslWorkLight').mockRejectedValueOnce(new Error('USB busy'));

  render(<BslWorkLight profileId="g3" connected ready adjustable />);
  const toggle = await screen.findByRole('switch', { name: 'Camera work light' });
  fireEvent.click(toggle);

  expect((await screen.findByRole('alert')).textContent).toContain('USB busy');
  expect(toggle.getAttribute('aria-checked')).toBe('false');
});

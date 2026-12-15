import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { BslDoorCheck } from '../BslDoorCheck';
import { machineService } from '../../../services/machineService';
import { useMachineStore } from '../../../stores/machineStore';

vi.mock('../../../services/machineService', () => ({ machineService: { setBslDoorCheck: vi.fn() } }));
const loadProfiles = vi.fn();
afterEach(() => { cleanup(); vi.clearAllMocks(); });

function show(enabled: boolean, disabled = false) {
  useMachineStore.setState({ loadProfiles });
  render(<BslDoorCheck profileId="profile-1" enabled={enabled} disabled={disabled} />);
  return screen.getByRole('button', { name: 'Door check' });
}

it('turns the door check off, saves it on the profile and reloads the profiles', async () => {
  vi.mocked(machineService.setBslDoorCheck).mockResolvedValue({} as never);
  const toggle = show(true);
  expect(toggle.getAttribute('aria-pressed')).toBe('true');
  expect(screen.queryByText(/Door check is off/)).toBeNull();
  fireEvent.click(toggle);
  await waitFor(() => expect(loadProfiles).toHaveBeenCalledTimes(1));
  expect(machineService.setBslDoorCheck).toHaveBeenCalledWith('profile-1', false);
});

it('warns while the door check is off and turns it back on', async () => {
  vi.mocked(machineService.setBslDoorCheck).mockResolvedValue({} as never);
  const toggle = show(false);
  expect(toggle.getAttribute('aria-pressed')).toBe('false');
  expect(screen.getByText('Door check is off. Jobs run with the door open. Wear safety glasses rated for this laser.')).toBeTruthy();
  fireEvent.click(toggle);
  await waitFor(() => expect(machineService.setBslDoorCheck).toHaveBeenCalledWith('profile-1', true));
});

it('shows why saving failed and cannot be changed during a job', async () => {
  vi.mocked(machineService.setBslDoorCheck).mockRejectedValue(new Error('Profile not found'));
  fireEvent.click(show(true));
  expect((await screen.findByRole('alert')).textContent).toBe('Profile not found');
  expect(loadProfiles).not.toHaveBeenCalled();
  cleanup();
  vi.clearAllMocks();
  fireEvent.click(show(true, true));
  expect(machineService.setBslDoorCheck).not.toHaveBeenCalled();
});

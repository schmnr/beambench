import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { ask } from '@tauri-apps/plugin-dialog';
import { invoke } from '@tauri-apps/api/core';
import { makeMachineProfile } from '../../../test-utils/projectFixtures';
import { DeviceFileTransfer } from '../DeviceFileTransfer';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ ask: vi.fn() }));
vi.mock('../../../stores/remoteHostStore', () => ({ useRemoteHostStore: () => false }));

afterEach(() => {
  cleanup();
  vi.resetAllMocks();
});

function renderTransfer(preset_id: string) {
  render(<DeviceFileTransfer
    profile={makeMachineProfile({ preset_id })}
    projectId="test"
    options={{ cut_selected_graphics: false, use_selection_origin: false, selected_object_ids: [] }}
  />);
  fireEvent.click(screen.getByText(/Experimental/));
}

it('only prepares the USB file when the operator cancels', async () => {
  vi.mocked(invoke).mockResolvedValue({ bytes: 256, revision: 'draft' });
  vi.mocked(ask).mockResolvedValue(false);
  renderTransfer('monport_reno45_pro');
  fireEvent.click(screen.getByRole('button'));
  await waitFor(() => expect(ask).toHaveBeenCalledOnce());
  expect(invoke).toHaveBeenCalledOnce();
  expect(invoke).toHaveBeenCalledWith('send_device_file', { request: expect.objectContaining({ reviewed: null, address: null }) });
});

it('includes the reviewed revision and destination only after confirming the head', async () => {
  vi.mocked(invoke).mockResolvedValue({ bytes: 512, revision: 'reviewed-job' });
  vi.mocked(ask).mockResolvedValue(true);
  renderTransfer('wecreat_lumos_fiber_50w');
  const address = '192.168.1.9';
  fireEvent.change(screen.getByRole('textbox'), { target: { value: address } });
  fireEvent.click(screen.getByRole('button'));
  await screen.findByRole('status');
  expect(ask).toHaveBeenCalledWith(expect.stringContaining('50 W fiber'), expect.anything());
  expect(invoke).toHaveBeenCalledTimes(2);
  expect(invoke).toHaveBeenLastCalledWith('send_device_file', { request: expect.objectContaining({ reviewed: 'reviewed-job', address }) });
});

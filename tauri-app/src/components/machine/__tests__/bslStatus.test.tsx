import { fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { machineService } from '../../../services/machineService';
import { BslUsbInspection } from '../BslUsbInspection';

afterEach(() => vi.restoreAllMocks());

it('reads the live board only on request and replaces a previous success with the next error', async () => {
  const read = vi.spyOn(machineService, 'readBslBoardStatus')
    .mockResolvedValueOnce({ connected: true, cache_ready: true, free_4k_blocks: 255, list_state: 'paused' })
    .mockRejectedValueOnce(new Error('USB board disconnected'));
  const view = render(<BslUsbInspection hasSdk={false} />);
  expect(screen.queryByRole('button', { name: 'Read G3 board status' })).toBeNull();
  view.rerender(<BslUsbInspection hasSdk />);
  const button = screen.getByRole('button', { name: 'Read G3 board status' });
  expect(read).not.toHaveBeenCalled();
  fireEvent.click(button);
  const status = await screen.findByRole('status');
  expect(status.textContent).toContain('255 free 4 KiB blocks');
  expect(status.textContent).toContain('A controller job list is paused.');
  fireEvent.click(button);
  expect((await screen.findByRole('alert')).textContent).toContain('USB board disconnected');
  expect(screen.queryByRole('status')).toBeNull();
});

it('does not report idle lists when the controller is disconnected', async () => {
  vi.spyOn(machineService, 'readBslBoardStatus').mockResolvedValue({
    connected: false, cache_ready: true, free_4k_blocks: 255, list_state: null,
  });
  render(<BslUsbInspection hasSdk />);
  fireEvent.click(screen.getByRole('button', { name: 'Read G3 board status' }));
  const status = await screen.findByRole('status');
  expect(status.textContent).toContain('disconnected');
  expect(status.textContent).not.toContain('idle');
});

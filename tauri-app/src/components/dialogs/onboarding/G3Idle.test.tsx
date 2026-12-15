import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { invoke } from '../../../services/invoke';
import { G3Idle } from './G3Idle';

vi.mock('../../../services/invoke', () => ({ invoke: vi.fn() }));
afterEach(() => { cleanup(); vi.resetAllMocks(); });
it('runs only on request and keeps a mismatch visible', async () => {
  vi.mocked(invoke).mockResolvedValue({ polls: 122, file: 'idle.pcap', request: [], reply: [25] });
  render(<G3Idle disabled={false} />);
  expect(invoke).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Record G3 idle' }));
  expect(invoke).toHaveBeenCalledWith('g3_capture', { mode: 'idle', confirmed: false });
  await screen.findByText(/Reply offsets 25/);
  screen.getByText(/122 complete polls/);
  screen.getByText(/verification is pending/);
});
it('keeps capture unavailable during scan', () => {
  render(<G3Idle disabled />);
  fireEvent.click(screen.getByRole('button', { name: 'Record G3 idle' }));
  expect(invoke).not.toHaveBeenCalled();
});
it('reports failures', async () => {
  vi.mocked(invoke).mockRejectedValue('Capture incomplete');
  render(<G3Idle disabled={false} />);
  fireEvent.click(screen.getByRole('button', { name: 'Record G3 idle' }));
  expect((await screen.findByRole('alert')).textContent).toBe('Capture incomplete');
});

it('requires slot confirmation once and separates wait review', async () => {
  vi.mocked(invoke).mockResolvedValue({ count: 230, file: 'wait.jsonl', counts: [113, 113, 2, 2], listMatch: true, exact: false });
  render(<G3Idle disabled={false} />);
  fireEvent.click(screen.getByRole('button', { name: 'Wait and stop' }));
  const run = () => screen.getByRole('button', { name: 'Run wait and stop' });
  fireEvent.click(run());
  expect(invoke).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Review last recording' }));
  await screen.findByText(/All four list transfers match/);
  screen.getByText(/full sequence differs/);
  expect(invoke).toHaveBeenCalledWith('g3_capture', { mode: 'review-wait', confirmed: false });
  fireEvent.click(screen.getByRole('checkbox'));
  fireEvent.click(run());
  await screen.findByText(/All four list transfers match/);
  expect(invoke).toHaveBeenCalledWith('g3_capture', { mode: 'wait', confirmed: true });
  expect((run() as HTMLButtonElement).disabled).toBe(true);
});
it('keeps a connection recording unverified', async () => {
  vi.mocked(invoke).mockResolvedValue({ count: 300, file: 'connect.jsonl', counts: [149, 149, 1, 1] });
  render(<G3Idle disabled={false} />);
  fireEvent.click(screen.getByRole('button', { name: 'Connection' }));
  fireEvent.click(screen.getByRole('button', { name: 'Record connection' }));
  await screen.findByText(/No independent connection reference/);
  expect(invoke).toHaveBeenCalledWith('g3_capture', { mode: 'connect', confirmed: false });
});
it('identifies the exact input difference without claiming a cover position', async () => {
  vi.mocked(invoke).mockResolvedValue({ polls: 127, file: 'idle.pcap', request: [], reply: [25], inputOnly: true, in8: 0 });
  render(<G3Idle disabled={false} />);
  fireEvent.click(screen.getByRole('button', { name: 'Record G3 idle' }));
  await screen.findByText(/Only the IN8 bit/);
  screen.getByText(/physical cover position is unverified/);
});

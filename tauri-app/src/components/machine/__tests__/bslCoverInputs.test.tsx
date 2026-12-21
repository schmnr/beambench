import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { machineService } from '../../../services/machineService';
import { BslInputCheck } from '../BslInputCheck';

vi.mock('../../../services/machineService', () => ({ machineService: { readBslInputs: vi.fn(), observeBslCover: vi.fn() } }));
const read = vi.mocked(machineService.readBslInputs);
const observe = vi.mocked(machineService.observeBslCover);
const closed = 'Read with cover closed';
const open = 'Read with cover open';
const reclosed = 'Read with cover closed again';
const button = (name: string) => screen.getByRole<HTMLButtonElement>('button', { name });
const record = (name: string) => fireEvent.click(button(name));
function sample(mask: number, previous: number | null) {
  read.mockResolvedValueOnce({ input_mask: mask, previous_mask: previous });
}
function show(coverInputBit: number) {
  render(<BslInputCheck diagnostics coverInputBit={coverInputBit} />);
  fireEvent.click(screen.getByText('Compare cover positions'));
}
afterEach(() => { cleanup(); read.mockReset(); observe.mockReset(); });

describe('observed cover positions', () => {
  it('guides older profiles through the comparison without diagnostic controls or raw readings', async () => {
    observe.mockResolvedValueOnce({ input_mask: 255, previous_mask: null, comparison_id: 'trial' })
      .mockResolvedValueOnce({ input_mask: 127, previous_mask: 255, comparison_id: 'trial' })
      .mockResolvedValueOnce({ input_mask: 255, previous_mask: 127, comparison_id: 'trial' });
    render(<BslInputCheck coverInputBit={7} />);
    fireEvent.click(screen.getByText('Compare cover positions'));
    expect(screen.queryByText('Read inputs')).toBeNull();
    for (const step of [closed, open, reclosed]) {
      await waitFor(() => expect(button(step).disabled).toBe(false));
      record(step);
    }
    expect(await screen.findByText('Done')).toBeTruthy();
    expect(screen.queryByText(/SDK bit|0x|1 → 0/)).toBeNull();
    expect(read).not.toHaveBeenCalled();
  });

  it.each([
    [7, 0xff, 0x7f, 0xff, '1 → 0 → 1', true],
    [7, 0xff, 0xef, 0xff, '1 → 1 → 1', false],
    [7, 0xff, 0x6f, 0xff, '1 → 0 → 1', false],
    [7, 0xff, 0x7f, 0x7f, '1 → 0 → 0', false],
    [31, 0, 0x80000000, 0, '0 → 1 → 0', true],
  ] as const)('compares the configured bit %i for masks %i, %i, %i', async (bit, a, b, c, levels, matched) => {
    observe.mockResolvedValueOnce({ input_mask: a, previous_mask: null, comparison_id: 'trial' })
      .mockResolvedValueOnce({ input_mask: b, previous_mask: a, comparison_id: 'trial' })
      .mockResolvedValueOnce({ input_mask: c, previous_mask: b, comparison_id: 'trial' });
    show(bit);
    expect(screen.getByText(`Profile cover input IN${bit + 1} (SDK bit ${bit})`)).toBeTruthy();
    record(closed);
    await waitFor(() => expect(button(open).disabled).toBe(false));
    record(open);
    await waitFor(() => expect(button(reclosed).disabled).toBe(false));
    record(reclosed);
    expect(await screen.findByText(levels)).toBeTruthy();
    expect(screen.getByText(matched ? /with the cover closed/ : 'The readings did not isolate the configured cover input.')).toBeTruthy();
    expect(observe.mock.calls).toEqual([['closed', bit, null], ['open', bit, 'trial'], ['reclosed', bit, 'trial']]);
    expect(read).not.toHaveBeenCalled();
    expect(button(reclosed).disabled).toBe(true);
    expect(button('Clear').className).not.toContain('bb-error');
    record('Clear');
    expect(button(closed).disabled).toBe(false);
    expect(button(open).disabled).toBe(true);
  });

  it('keeps ordinary input readings available without a door setup workflow', async () => {
    sample(0xff, null);
    render(<BslInputCheck diagnostics />);
    expect(screen.queryByText('Compare cover positions')).toBeNull();
    record('Read inputs');
    expect(await screen.findByText('0x000000ff')).toBeTruthy();
    expect(observe).not.toHaveBeenCalled();
  });

  it.each(['reconnected', 'lost baseline', 'read failed'])(
    'discards the comparison if %s', async (reason) => {
      observe.mockResolvedValueOnce({ input_mask: 0xff, previous_mask: null, comparison_id: 'trial' });
      if (reason === 'read failed') observe.mockRejectedValueOnce(new Error('Board disconnected'));
      else observe.mockResolvedValueOnce({
        input_mask: 0x7f, previous_mask: reason === 'reconnected' ? null : 0x7e, comparison_id: 'trial',
      });
      show(7);
      record(closed);
      await waitFor(() => expect(button(open).disabled).toBe(false));
      record(open);
      expect(await screen.findByRole('alert')).toBeTruthy();
      expect(screen.queryByText('0x000000ff')).toBeNull();
      expect(button(closed).disabled).toBe(false);
      expect(button(reclosed).disabled).toBe(true);
    },
  );

  it('drops a partial comparison if an unlabelled read observes another level', async () => {
    observe.mockResolvedValueOnce({ input_mask: 0xff, previous_mask: null, comparison_id: 'trial' });
    sample(0x7f, 0xff);
    show(7);
    record(closed);
    await waitFor(() => expect(button(open).disabled).toBe(false));
    record('Read inputs');
    expect(await screen.findByRole('alert')).toBeTruthy();
    expect(screen.getByText('0x0000007f')).toBeTruthy();
    expect(button(open).disabled).toBe(true);
  });
});

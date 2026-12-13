import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { machineService } from '../../../services/machineService';
import { G3InputCheck } from '../G3InputCheck';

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
function pair(mask: number, previous: number | null) {
  sample(mask, previous);
  sample(mask, mask);
}
function show(coverInputBit?: number) {
  render(<G3InputCheck coverInputBit={coverInputBit} />);
  fireEvent.click(screen.getByText('Compare cover positions'));
}
afterEach(() => { cleanup(); read.mockReset(); observe.mockReset(); });

describe('observed G3 cover positions', () => {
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
  });

  it.each([
    [0xffffffff, 0xffffff7f, 0xffffffff, 'SDK bit 7 read 1 with the cover closed and 0 with it open.'],
    [0, 0x80000000, 0, 'SDK bit 31 read 0 with the cover closed and 1 with it open.'],
    [0xffffffff, 0xffffffff, 0xffffffff, null],
    [0xff, 0xfc, 0xff, null],
    [0xff, 0x7f, 0xfe, null],
  ] as const)('compares stable reads at %i, %i, %i', async (first, second, third, result) => {
    pair(first, null);
    pair(second, first);
    pair(third, second);
    show();
    expect(read).not.toHaveBeenCalled();
    expect(button(open).disabled).toBe(true);
    record(closed);
    await waitFor(() => expect(button(open).disabled).toBe(false));
    record(open);
    await waitFor(() => expect(button(reclosed).disabled).toBe(false));
    record(reclosed);
    expect(await screen.findByText(result ?? 'The three readings showed no single repeatable bit change.')).toBeTruthy();
    expect(read).toHaveBeenCalledTimes(6);
    expect(button(reclosed).disabled).toBe(true);
    // Clearing readings is not a stop or an alarm, so it is not drawn red.
    expect(button('Clear').className).not.toContain('bb-error');
    record('Clear');
    expect(button(closed).disabled).toBe(false);
    expect(button(open).disabled).toBe(true);
  });

  it.each(['different consecutive masks', 'reconnected', 'lost baseline within a pair', 'read failed'])(
    'discards the comparison if %s', async (reason) => {
      pair(0xff, null);
      sample(0x7f, reason === 'reconnected' ? null : 0xff);
      if (reason === 'read failed') read.mockRejectedValueOnce(new Error('Board disconnected'));
      else sample(reason === 'different consecutive masks' ? 0x7e : 0x7f, reason === 'lost baseline within a pair' ? null : 0x7f);
      show();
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
    pair(0xff, null);
    sample(0x7f, 0xff);
    show();
    record(closed);
    await waitFor(() => expect(button(open).disabled).toBe(false));
    record('Read G3 inputs');
    expect(await screen.findByRole('alert')).toBeTruthy();
    expect(screen.getByText('0x0000007f')).toBeTruthy();
    expect(button(open).disabled).toBe(true);
  });
});

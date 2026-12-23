import { afterEach, expect, it, vi } from 'vitest';
import { saveGrblAutoBackup } from '../grblSettingsMetadata';
import { saveRuidaAutoBackup } from '../ruidaSettingsMetadata';

afterEach(() => vi.restoreAllMocks());

it.each([
  ['GRBL', () => saveGrblAutoBackup({ $30: '1000' }, null, null)],
  ['Ruida', () => saveRuidaAutoBackup([], null, null)],
] as const)('%s stops on denied storage or missing readback', (_, save) => {
  const write = vi.spyOn(Storage.prototype, 'setItem');
  vi.spyOn(Storage.prototype, 'getItem').mockImplementationOnce(() => {
    throw new Error('read failed');
  });
  expect(save).toThrow('read failed');
  expect(write).not.toHaveBeenCalled();
  write.mockImplementationOnce(() => {
    throw new Error('quota');
  });
  expect(save).toThrow('quota');
  write.mockImplementationOnce(() => {});
  expect(save).toThrow('verified');
});

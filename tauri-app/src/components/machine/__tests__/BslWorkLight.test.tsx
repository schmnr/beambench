import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { BslWorkLight } from '../BslWorkLight';
import { machineService } from '../../../services/machineService';
import '../../../i18n';

afterEach(() => { cleanup(); vi.restoreAllMocks(); });

it('changes brightness only on Apply, then locks the controls while busy', async () => {
  vi.spyOn(machineService, 'bslStatusAvailable').mockResolvedValue(true);
  vi.spyOn(machineService, 'bslWorkLightConfigured').mockResolvedValue(true);
  const send = vi.spyOn(machineService, 'setBslWorkLight').mockResolvedValue(undefined);
  const view = render(<BslWorkLight connected ready adjustable />);
  fireEvent.click(await screen.findByRole('combobox', { name: 'Brightness' }));
  fireEvent.click(screen.getByRole('option', { name: '40' }));
  expect(send).not.toHaveBeenCalled();
  const apply = screen.getByRole('button', { name: 'Apply' });
  fireEvent.click(apply);
  await waitFor(() => expect(send).toHaveBeenCalledExactlyOnceWith('level40'));
  view.rerender(<BslWorkLight connected adjustable ready={false} />);
  expect((apply as HTMLButtonElement).disabled).toBe(true);
  view.rerender(<BslWorkLight connected ready />);
  expect(screen.queryByRole('combobox')).toBeNull();
});

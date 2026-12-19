import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { PrivateArchive } from './PrivateArchive';
import { invoke } from '../../../services/invoke';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { addFiles } from '../../../services/laserEvidenceArchive';
import '../../../i18n';

vi.mock('../../../services/invoke', () => ({ invoke: vi.fn() }));
vi.mock('../../../services/laserEvidenceArchive', () => ({
  addFiles: vi.fn(async () => [{
    sha256: 'abc123', kind: 'project', bytes: 12, gzipBase64: 'private', notes: '', projectHash: '',
  }]),
}));
afterEach(() => { cleanup(); vi.clearAllMocks(); });

it('keeps the raw archive local, resets approval after edits and saves only on request', async () => {
  const previous = useOnboardingStore.getState().evidence;
  vi.mocked(invoke).mockResolvedValue(true);
  const { container } = render(<PrivateArchive disabled={false} />);
  fireEvent.click(screen.getByText('Private USB archive on this computer'));
  fireEvent.change(container.querySelectorAll('input[type=file]')[1], {
    target: { files: [new File(['project'], 'private-name.orzr')] },
  });
  const consent = await screen.findByLabelText(/Save these complete recordings/);
  const save = screen.getByRole('button', { name: 'Save driver bundle' });
  fireEvent.click(screen.getByLabelText('Machine details (optional)'));
  fireEvent.click(consent);
  fireEvent.change(screen.getByLabelText('Firmware version'), { target: { value: '1.2.3' } });
  expect((save as HTMLButtonElement).disabled).toBe(true);
  expect(invoke).not.toHaveBeenCalled();
  fireEvent.click(consent);
  fireEvent.click(save);
  await waitFor(() => expect(invoke).toHaveBeenCalledTimes(1));
  expect(invoke).toHaveBeenCalledWith('onboarding_save_payload', expect.objectContaining({
    trace: expect.objectContaining({ archive: expect.objectContaining({
      machine: expect.objectContaining({ firmware: '1.2.3' }),
    }) }),
  }));
  expect(useOnboardingStore.getState().evidence).toBe(previous);
  expect(within(container).getByRole('status').textContent).toMatch(/Nothing was uploaded/);
});

it('shows a specific reason when an archive file is rejected', async () => {
  vi.mocked(addFiles).mockRejectedValueOnce(new Error('pcapng'));
  const { container } = render(<PrivateArchive disabled={false} />);
  fireEvent.click(screen.getByText('Private USB archive on this computer'));
  fireEvent.change(container.querySelectorAll('input[type=file]')[0], {
    target: { files: [new File(['x'], 'session.pcap')] },
  });
  await waitFor(() => expect(within(container).getByRole('status').textContent).toMatch(/pcapng/i));
});

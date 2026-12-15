import { afterEach, describe, expect, it, vi } from 'vitest';
import { notifyMachineError } from '../usbAccess';
import { machineService } from '../machineService';
import { useNotificationStore } from '../../stores/notificationStore';

const toasts = () => useNotificationStore.getState().notifications;

describe('Linux USB access', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    useNotificationStore.setState({ notifications: [] });
  });

  it('offers to allow USB access when Linux refused the laser', async () => {
    const allow = vi.spyOn(machineService, 'allowUsbAccess').mockResolvedValue();
    notifyMachineError('[usb_access_refused] Opening the laser over USB failed: permission denied');
    const [toast] = toasts();
    expect(toast.message).toContain('Allow USB access, then connect again');
    expect(toast.message).not.toContain('usb_access_refused');
    expect(toast.actionLabel).toBe('Allow USB access');
    // It tells the user what to do, so it is not offered as a bug report.
    expect(toast.reportable).toBeFalsy();
    toast.onAction?.();
    await vi.waitFor(() => expect(toasts().some((t) => t.type === 'success')).toBe(true));
    expect(allow).toHaveBeenCalledTimes(1);
    expect(toasts().find((t) => t.type === 'success')?.message).toContain('Connect again');
  });

  it('says so when the password prompt was closed', async () => {
    vi.spyOn(machineService, 'allowUsbAccess')
      .mockRejectedValue('[usb_access_not_allowed] USB access was not changed.');
    notifyMachineError('[usb_access_refused] JCZ USB transport failed');
    toasts()[0].onAction?.();
    await vi.waitFor(() => expect(
      toasts().some((t) => t.message.includes('password prompt was closed')),
    ).toBe(true));
  });

  it('shows any other failure as before, with no button', () => {
    notifyMachineError('The selected galvo laser is not connected.');
    const [toast] = toasts();
    expect(toast.actionLabel).toBeUndefined();
    expect(toast.message).toContain('not connected');
  });
});

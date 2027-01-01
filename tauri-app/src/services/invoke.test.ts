import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke as tauriInvoke } from '@tauri-apps/api/core';
import { useRemoteHostStore } from '../stores/remoteHostStore';
import { invocationFailureContext, invoke } from './invoke';
import { machineService } from './machineService';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));

describe('failed invocation diagnostics', () => {
  beforeEach(() => {
    vi.mocked(tauriInvoke).mockReset();
  });

  it('preserves successful values and invocation arguments', async () => {
    vi.mocked(tauriInvoke).mockResolvedValue({ ok: true });
    expect(await invoke('successful_command', { id: 'local-id' })).toEqual({ ok: true });
    expect(tauriInvoke).toHaveBeenCalledWith('successful_command', { id: 'local-id' });
    expect(invocationFailureContext('success', (detail) => detail)).toBeUndefined();
  });

  it('preserves the original rejection and matches its localized toast without saving arguments', async () => {
    vi.mocked(tauriInvoke).mockRejectedValue('No active machine profile');
    await expect(invoke('bind_active_machine_profile', { privatePath: '/private/design.svg' }))
      .rejects.toBe('No active machine profile');
    const context = invocationFailureContext('Configure a machine', () => 'Configure a machine');
    expect(context?.action).toBe('bind_active_machine_profile');
    expect(context?.error_details).toEqual({ backend_error: 'No active machine profile' });
    expect(JSON.stringify(context)).not.toContain('/private/design.svg');
  });

  it.each([
    ['manual_connect_no_status', 'serial_open_no_response'],
    ['serial_data_no_status', 'serial_data_no_status'],
    ['serial_status_write_failed', 'serial_status_write_failed'],
  ])('keeps the manual probe result %s with its localized toast', async (tag, code) => {
    const message = `[${tag}] COM7 opened at 115200 baud.`;
    vi.mocked(tauriInvoke).mockRejectedValueOnce(message);
    await expect(invoke('connect_serial_manually')).rejects.toBe(message);
    expect(invocationFailureContext('translated', () => 'translated')?.error_code).toBe(code);
  });

  it('correlates separate errors and keeps the latest matching command', async () => {
    vi.mocked(tauriInvoke).mockRejectedValueOnce('first failure').mockRejectedValueOnce('second failure');
    await Promise.allSettled([invoke('first_action'), invoke('second_action')]);
    expect(invocationFailureContext('first failure', (detail) => detail)?.action).toBe('first_action');
    expect(invocationFailureContext('second failure', (detail) => detail)?.action).toBe('second_action');
    vi.mocked(tauriInvoke).mockRejectedValue('first failure');
    await expect(invoke('retried_action')).rejects.toBe('first failure');
    expect(invocationFailureContext('first failure', (detail) => detail)?.action).toBe('retried_action');
  });

  it('does not attribute a later notification to an old command failure', async () => {
    const now = vi.spyOn(Date, 'now').mockReturnValue(1_000_000);
    try {
      vi.mocked(tauriInvoke).mockRejectedValue('expired failure');
      await expect(invoke('expired_action')).rejects.toBe('expired failure');
      now.mockReturnValue(1_030_001);
      expect(invocationFailureContext('expired failure', (detail) => detail)).toBeUndefined();
    } finally {
      now.mockRestore();
    }
  });
});

describe('machine destination guard', () => {
  beforeEach(() => { vi.mocked(tauriInvoke).mockReset().mockResolvedValue(undefined); });
  afterEach(() => { useRemoteHostStore.setState({ enabled: false }); vi.clearAllMocks(); });
  it('passes a calibration frame ID through IPC and never retries an unscoped cancel', async () => {
    await machineService.cancelJob('square');
    expect(tauriInvoke).toHaveBeenCalledExactlyOnceWith('cancel_job', { expectedFrameId: 'square' });
    useRemoteHostStore.setState({ enabled: true });
    await expect(machineService.cancelJob('square')).rejects.toThrow('[remote_mode_local_control]');
    expect(tauriInvoke).toHaveBeenCalledTimes(1);
  });
  it('routes global emergency stop to the selected host without waiting for pending work', async () => {
    useRemoteHostStore.setState({ enabled: true, busy: true });
    await invoke('emergency_stop');
    expect(tauriInvoke).toHaveBeenCalledExactlyOnceWith('remote_host_request', { path: '/api/v1/machine/emergency-stop', body: {} });
  });
  it('blocks local motion and laser starts while allowing normal project editing', async () => {
    useRemoteHostStore.setState({ enabled: true });
    for (const command of ['start_job', 'check_bsl_stop', 'read_bsl_inputs', 'read_bsl_axes', 'machine_jog', 'begin_controller_connection', 'connect_machine_candidate', 'quality_test_start', 'quality_test_frame', 'laser_fire_start']) {
      await expect(invoke(command)).rejects.toThrow('remote host controls');
    }
    expect(tauriInvoke).not.toHaveBeenCalled();
    await invoke('set_start_from', { mode: 'absolute_coords' });
    expect(tauriInvoke).toHaveBeenCalledExactlyOnceWith('set_start_from', { mode: 'absolute_coords' });
  });
});

describe('remote mode', () => {
  afterEach(() => {
    useRemoteHostStore.setState({ enabled: false });
  });

  it('blocks local controller files, settings, positioning and camera operations', async () => {
    vi.mocked(tauriInvoke).mockReset();
    useRemoteHostStore.setState({ enabled: true });
    for (const command of [
      'ruida_list_files', 'ruida_send_job', 'ruida_run_file', 'ruida_delete_files',
      'ruida_upload_rd_file', 'read_ruida_settings', 'write_ruida_settings',
      'ruida_apply_rotary_settings', 'ruida_rotary_test_turn', 'capture_print_and_cut_machine_position',
      'capture_pin_point_position', 'capture_aliencell_camera', 'capture_xtool_v2_camera',
      'pair_xtool_v2', 'xtool_v2_measure', 'cancel_job', 'finish_framing',
    ]) {
      await expect(invoke(command)).rejects.toThrow('[remote_mode_local_control]');
    }
    expect(tauriInvoke).not.toHaveBeenCalled();
  });

  it('keeps focus controls local', async () => {
    vi.mocked(tauriInvoke).mockReset();
    useRemoteHostStore.setState({ enabled: true });
    await expect(invoke('confirm_bsl_focus_controller')).rejects.toThrow('[remote_mode_local_control]');
    await expect(invoke('bsl_focus_reference')).rejects.toThrow('[remote_mode_local_control]');
    await expect(invoke('save_bsl_focus')).rejects.toThrow('[remote_mode_local_control]');
    expect(tauriInvoke).not.toHaveBeenCalled();
  });

  it('refuses a manual serial connection on this computer while remote mode is selected', async () => {
    vi.mocked(tauriInvoke).mockReset();
    useRemoteHostStore.setState({ enabled: true });

    await expect(
      invoke('connect_serial_manually', { portName: 'COM7', baudRate: 115200 }),
    ).rejects.toThrow('[remote_mode_local_control]');
    expect(tauriInvoke).not.toHaveBeenCalled();
  });

  it('blocks the onboarding hardware commands', async () => {
    vi.mocked(tauriInvoke).mockReset();
    useRemoteHostStore.setState({ enabled: true });

    for (const command of [
      'onboarding_capture_baseline',
      'onboarding_capture_attached',
      'onboarding_artisan_status',
      'onboarding_run_safe_probe',
      'onboarding_create_draft_profile',
      'onboarding_news',
    ]) {
      await expect(invoke(command)).rejects.toThrow('[remote_mode_local_control]');
    }
    expect(tauriInvoke).not.toHaveBeenCalled();
  });
});


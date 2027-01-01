import { invoke as tauriInvoke, type InvokeArgs, type InvokeOptions } from '@tauri-apps/api/core';
import { useRemoteHostStore } from '../stores/remoteHostStore';
import type { FeedbackSourceContext } from '../types/feedback';

const localMachineCommands = new Set([
  'read_e3_status',
  'begin_controller_connection',
  'begin_network_controller_connection',
  'begin_usb_controller_connection',
  'cancel_job',
  'check_job_continue',
  'connect_machine',
  'connect_serial_manually',
  'connect_machine_candidate',
  'continue_controller_connection',
  'disconnect_machine',
  'discard_job_recovery',
  'emergency_stop',
  'finish_framing',
  'frame_job',
  'update_frame',
  'get_job_recovery',
  'laser_fire_keepalive',
  'laser_fire_start',
  'laser_fire_stop',
  'machine_home',
  'request_output_off',
  'machine_jog',
  'machine_jog_cancel',
  'machine_unlock',
  'move_laser_to',
  'move_laser_to_machine',
  'move_laser_to_project_point',
  'pause_job',
  'reset_work_origin',
  'resume_job',
  'run_macro',
  'run_preflight_check',
  'send_gcode_line',
  'set_feed_override',
  'set_grbl_setting',
  'set_spindle_override',
  'set_work_origin',
  'check_bsl_stop',
  'ruida_list_files',
  'ruida_send_job',
  'ruida_run_file',
  'ruida_delete_files',
  'ruida_upload_rd_file',
  'read_ruida_settings',
  'write_ruida_settings',
  'ruida_apply_rotary_settings',
  'ruida_rotary_test_turn',
  'capture_print_and_cut_machine_position',
  'capture_pin_point_position',
  'capture_aliencell_camera',
  'capture_xtool_v2_camera',
  'pair_xtool_v2',
  'xtool_v2_measure',
  'read_bsl_inputs',
  'detect_galvo_input_pin',
  'set_galvo_foot_pedal_armed',
  'backup_bsl_board',
  'observe_bsl_cover',
  'read_bsl_axes',
  'start_job',
  'start_job_continue',
  'frame_job_continue_remainder',
  'quality_test_frame',
  'quality_test_start',
  'quality_test_bsl_frame',
  'step_bsl_lift',
  'galvo_rotary_turn',
  'galvo_burn_red_dot_test_square',
  'galvo_frame_red_dot_test_square',
  'galvo_burn_field_cal_pattern',
  'galvo_frame_field_cal_pattern',
  'galvo_frame_center_crosshair',
  'frame_galvo_rotary_centerline',
  'move_galvo_z_axis',
  'gcode_rotary_test_turn',
  'autofocus_bsl',
  'bsl_height_action',
  'save_bsl_focus',
  'bsl_focus_reference',
  'confirm_bsl_focus_controller',
  'align_bsl_camera',
  'preview_bsl_frame',
  'update_bsl_frame',
  'return_to_homed_xy',
  'set_bsl_work_light',
  'allow_usb_access',
  'onboarding_finish_recording',
  'onboarding_enable_discovery',
  'onboarding_passive_usb',
  'onboarding_observe',
  'onboarding_network_lasers',
  'onboarding_adapters',
  'onboarding_payload',
  'onboarding_settings',
  'first_use_console',
  'onboarding_save_payload',
  'submit_discovery_report',
  'onboarding_discovery_details',
  'onboarding_capture_baseline',
  'onboarding_capture_attached',
  'onboarding_artisan_status',
  'onboarding_run_safe_probe',
  'onboarding_create_draft_profile',
  'onboarding_news',
]);

const failures: { command: string; message: string; at: number }[] = [];

/** Preserve the failed command name without retaining command arguments. */
export async function invoke<T>(
  command: string,
  ...args: [InvokeArgs?, InvokeOptions?]
): Promise<T> {
  try {
    if (useRemoteHostStore.getState().enabled && command === 'emergency_stop') {
      await tauriInvoke('remote_host_request', {
        path: '/api/v1/machine/emergency-stop',
        body: {},
      });
      return undefined as T;
    }
    if (useRemoteHostStore.getState().enabled && localMachineCommands.has(command)) {
      throw new Error(
        '[remote_mode_local_control] Use the remote host controls in the Laser panel while remote mode is selected.',
      );
    }
    return await tauriInvoke<T>(command, ...args);
  } catch (error) {
    failures.push({ command, message: String(error), at: Date.now() });
    if (failures.length > 32) failures.shift();
    throw error;
  }
}

export function invocationFailureContext(
  message: string,
  localize: (detail: string) => string,
): Partial<FeedbackSourceContext> | undefined {
  const failure = [...failures].reverse().find((entry) => {
    const age = Date.now() - entry.at;
    return (
      age >= 0 &&
      age <= 30_000 &&
      (message === entry.message || message === localize(entry.message))
    );
  });
  if (!failure) return undefined;
  // Keep the outcome attached to this toast if another connection happens
  // before the user opens the report.
  const serialCode = failure.command === 'connect_serial_manually'
    ? failure.message.match(/^\[(manual_connect_no_status|serial_data_no_status|serial_status_write_failed)\]/u)?.[1]
    : undefined;
  return {
    action: failure.command,
    ...(serialCode && { error_code: serialCode === 'manual_connect_no_status' ? 'serial_open_no_response' : serialCode }),
    correlation_ts: new Date(failure.at).toISOString(),
    error_details: { backend_error: failure.message },
  };
}

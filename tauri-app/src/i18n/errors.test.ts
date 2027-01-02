import { describe, expect, it } from 'vitest';
import {
  isInstructionMessage,
  localizeBackendMessage,
  localizeImportWarning,
  localizePdfImportError,
  wrapBackendError,
} from './errors';
import i18n, { SUPPORTED_LOCALES } from './index';
import { useAppStore } from '../stores/appStore';
import type { AppSettings } from '../types/commands';

describe('wrapBackendError', () => {
  it.each([
    ['galvo_io_door_open', 'dialog.device_settings.galvo_io_door_pin', 'Safety door opened on IN3 during marking.'],
    ['ruida_duplicate_file', 'panels.machine.ruida_files.filename_label', 'Controller already contains a file named SIGN1.'],
  ])('identifies the control and retains device details for %s', (code, label, detail) => {
    const message = wrapBackendError(`[${code}] ${detail}`);
    expect(message).toContain(i18n.t(label));
    expect(message).toContain(detail);
    expect(message).not.toContain(code);
  });

  it.each(SUPPORTED_LOCALES)('explains GRBL stops and keeps the controller detail in %s', async (locale) => {
    const previous = i18n.language;
    try {
      await i18n.changeLanguage(locale);
      for (let code = 1; code <= 9; code++) {
        expect(wrapBackendError(`GRBL alarm ${code}`)).toBe(`GRBL ${code} · ${i18n.t(`errors.grbl_alarm_${code}`)}`);
      }
      expect(wrapBackendError('GRBL alarm 21')).toContain('GRBL alarm 21');
      expect(wrapBackendError('[grbl_restart] The controller restarted.')).toBe(i18n.t('errors.grbl_restart'));
      const detail = 'I/O error: could not query COM3 input buffer: El dispositivo no reconoce el comando. (Windows error 22)';
      const result = wrapBackendError(`Job streaming tick failed: GRBL error: transport error: ${detail}`);
      expect(result).toBe(i18n.t('errors.grbl_connection_lost', { detail }));
      expect(result).toContain(detail);
      const lost = 'Controller polling failed: could not query COM5 input buffer: Access is denied. (Windows error 5)';
      expect(wrapBackendError(`[controller_connection_lost] ${lost}`))
        .toBe(i18n.t('errors.grbl_connection_lost', { detail: lost }));
    } finally {
      await i18n.changeLanguage(previous);
    }
  });

  it.each(SUPPORTED_LOCALES)('explains where and why a macro stopped in %s', async (locale) => {
    const previousLanguage = i18n.language;
    try {
      await i18n.changeLanguage(locale);
      const cases: [string, string, Record<string, string>][] = [
        [
          '[macro_line_failed] The macro stopped at line 2 (G999 (test)): the controller answered error:20. Later lines were not sent.',
          'errors.macro_line_failed',
          { line: '2', command: 'G999 (test)', reason: 'error:20' },
        ],
        [
          '[autofocus_failed] Autofocus did not finish. The laser answered error:5.',
          'errors.autofocus_failed',
          { reason: 'error:5' },
        ],
        [
          '[macro_no_reply] The controller did not answer line 3 ($H) of the macro within 120 seconds. Later lines were not sent.',
          'errors.macro_no_reply',
          { line: '3', command: '$H', seconds: '120' },
        ],
        [
          '[macro_interrupted] The macro was interrupted before line 4 was acknowledged. Later lines were not sent.',
          'errors.macro_interrupted',
          { line: '4' },
        ],
      ];
      for (const [raw, key, values] of cases) {
        const translated = wrapBackendError(`Error: ${raw}`);
        expect(translated).toBe(i18n.t(key, values));
        for (const value of Object.values(values)) {
          expect(translated).toContain(value);
        }
        if (locale !== 'en') {
          expect(translated).not.toBe(i18n.t(key, { ...values, lng: 'en' }));
        }
      }
    } finally {
      await i18n.changeLanguage(previousLanguage);
    }
  });

  it.each(SUPPORTED_LOCALES)('names the machine profiles that lost a value in %s', async (locale) => {
    const previousLanguage = i18n.language;
    try {
      await i18n.changeLanguage(locale);
      const translated = wrapBackendError(
        '[machine_profiles_repaired] Some values in these machine profiles could not be read and were reset to defaults: "CO2", "Desk laser". Check them before running a job.',
      );
      expect(translated).toBe(
        i18n.t('errors.machine_profiles_repaired', { profiles: 'CO2, Desk laser' }),
      );
      expect(translated).toContain('CO2, Desk laser');
      if (locale !== 'en') {
        expect(translated).not.toBe(
          i18n.t('errors.machine_profiles_repaired', { profiles: 'CO2, Desk laser', lng: 'en' }),
        );
      }
    } finally {
      await i18n.changeLanguage(previousLanguage);
    }
  });

  it.each(SUPPORTED_LOCALES)('localizes release safety messages in %s', async (locale) => {
    const previousLanguage = i18n.language;
    try {
      await i18n.changeLanguage(locale);
      for (const key of [
        'job_preparation_stopped',
        'sleep_protection_failed',
        'raster_plan_too_complex',
        'depth_map_too_large',
        'settings_file_recovered',
        'settings_save_failed',
        'settings_folder_unusable',
        'project_file_damaged',
        'macro_running',
        'autofocus_unfinished',
        'project_changed_on_disk',
        'update_needs_first_window',
        'update_close_other_windows',
        'layers_migrated_on_open',
        'edit_invalid_geometry',
        'edit_internal_error',
      ]) {
        const translated = wrapBackendError(`Error: [${key}] Backend diagnostic detail`);
        expect(translated).toBe(i18n.t(`errors.${key}`));
        expect(translated).not.toContain('Backend diagnostic detail');
        if (locale !== 'en') {
          expect(translated).not.toBe(i18n.t(`errors.${key}`, { lng: 'en' }));
        }
      }
      const missing = wrapBackendError('Error: [project_file_missing] The project file was moved or deleted: C:\\gone.lzrproj');
      expect(missing).toContain(i18n.t('menus.recent_projects.label'));
      expect(missing).toContain(i18n.t('menus.file.open'));
      expect(missing).not.toMatch(/\{(recent|open)\}/);
      expect(missing).not.toContain('gone.lzrproj');
      if (locale !== 'en') {
        expect(i18n.getResource(locale, 'translation', 'errors.project_file_missing')).not.toBe(
          i18n.getResource('en', 'translation', 'errors.project_file_missing'),
        );
      }
      for (const key of ['controller_choice.transport_network', 'panels.machine.laser.frame_speed']) {
        if (locale !== 'en') expect(i18n.t(key)).not.toBe(i18n.t(key, { lng: 'en' }));
      }
    } finally {
      await i18n.changeLanguage(previousLanguage);
    }
  });

  it('shows the layer compatibility guidance in Brazilian Portuguese after a backend rejection', async () => {
    const previousLanguage = i18n.language;
    try {
      await i18n.changeLanguage('pt-BR');
      expect(wrapBackendError('[image_layer_images_only] Image layers hold only raster objects; place vector content on a non-image layer'))
        .toContain('Camadas de imagem só aceitam imagens');
      expect(wrapBackendError('[images_need_image_layer] Raster objects can only live on image layers'))
        .toBe('Mova as imagens para uma camada de imagem.');
    } finally {
      await i18n.changeLanguage(previousLanguage);
    }
  });

  it('names the newer Beam Bench version for projects it cannot safely open', () => {
    expect(
      wrapBackendError(
        'Failed to open project: validation error: [project_too_new] This project uses file format 2.0 from Beam Bench 0.4.1. Update Beam Bench to open it.',
      ),
    ).toBe(i18n.t('errors.project_too_new', { version: '0.4.1' }));
    expect(
      wrapBackendError(
        '[project_from_newer_app] This project was saved by Beam Bench 0.3.0. Saving it here may drop settings this version does not support.',
      ),
    ).toBe(i18n.t('errors.project_from_newer_app', { version: '0.3.0' }));
    expect(i18n.t('errors.project_too_new', { version: '0.4.1' })).toContain('0.4.1');
  });

  it('names the object that blocked a save with an invalid value', () => {
    expect(
      wrapBackendError(
        "Save failed: validation error: [project_invalid_value] 'Logo outline' has an invalid size or position, so the project was not saved. Undo the last change to it, or delete it, then save again.",
      ),
    ).toBe(i18n.t('errors.project_invalid_value_object', { name: 'Logo outline' }));
    expect(
      wrapBackendError('[project_invalid_value] The project has an invalid setting value, so it was not saved.'),
    ).toBe(i18n.t('errors.project_invalid_value'));
  });

  it('translates the machine-zero and absolute-move homing gates into direct instructions', () => {
    expect(
      wrapBackendError('[machine_zero_requires_home] Home the machine again to establish a verified return position'),
    ).toBe('Home the machine first to return to homed XY.');
    expect(
      wrapBackendError('[machine_zero_requires_home] Machine-zero moves require homing in the current session first'),
    ).toBe('Home the machine first to return to homed XY.');
    expect(
      wrapBackendError('Error: [machine_zero_requires_home] Machine-zero moves require homing in the current session first'),
    ).toBe('Home the machine first to return to homed XY.');
    expect(
      wrapBackendError('Operation failed: Error: [machine_zero_requires_home] Machine-zero moves require homing in the current session first'),
    ).toBe('Home the machine first to return to homed XY.');
    expect(
      wrapBackendError('[absolute_move_requires_home] Absolute machine-coordinate moves require homing in the current session first'),
    ).toBe('Home the machine first to move to an absolute position.');
    expect(
      wrapBackendError('Error: [absolute_move_requires_home] Absolute machine-coordinate moves require homing in the current session first'),
    ).toBe('Home the machine first to move to an absolute position.');
    expect(
      wrapBackendError('[absolute_move_homing_disabled] Absolute machine-coordinate moves require homing, but controller homing is disabled ($22=0)'),
    ).toBe('Absolute positioning requires homing, but controller homing is disabled ($22=0).');
    expect(
      wrapBackendError('[no_enabled_output_to_position] The project has no enabled output to position'),
    ).toBe('Add or enable artwork before positioning relative to the job.');
  });

  it('keeps unknown backend errors wrapped with their original detail', () => {
    expect(wrapBackendError('Unexpected backend detail')).toBe(
      'Operation failed: Unexpected backend detail',
    );
  });

  it('uses the stable serial error code even when Windows localizes the detail', () => {
    expect(
      wrapBackendError(
        'transport error: [serial_port_unavailable] Could not open COM5: Accès refusé. The port may be in use by another application or the controller may have been disconnected.',
      ),
    ).toBe(
      'Could not open COM5. Another application may be using this port, or the controller may have been disconnected. Close other laser or serial software, reconnect the controller, and try again.',
    );
  });

  it('distinguishes a Windows open timeout from a port that opened without a reply', () => {
    const shown = wrapBackendError(
      'transport error: [serial_open_timeout] Could not open COM8: CreateFileW failed: Zeitüberschreitung. (Windows error 121).',
    );
    expect(shown).toContain('Windows timed out opening COM8 (error 121)');
    expect(shown).toContain('select the port that reappears');
    expect(shown).not.toMatch(/driver|another application/i);
  });

  it('explains a Windows serial device failure without blaming another application', () => {
    const shown = wrapBackendError(
      "transport error: [serial_device_not_functioning] Could not start COM4: SetCommState failed: Um dispositivo conectado ao sistema não está funcionando. (Windows error 31). Windows reported that the USB serial adapter is not functioning. Unplug the laser's USB cable and plug it back in, try a different USB port or cable, then try again. If it keeps failing, reinstall the laser's USB serial driver.",
    );
    expect(shown).toBe(
      "Windows could not start the USB serial adapter on COM4. Unplug the laser's USB cable and plug it back in, try a different USB port or cable, then try again. If it keeps failing, reinstall the laser's USB serial driver (CH340 on most diode lasers).",
    );
    expect(shown).not.toMatch(/another application/iu);
  });

  it('uses the stable Lihuiyu driver code instead of exposing the backend exception', () => {
    expect(
      wrapBackendError(
        '[lihuiyu_incompatible_windows_driver] the CH341 device uses Windows driver CH341PAR',
      ),
    ).toBe(
      'This Lihuiyu controller is using an incompatible Windows USB driver. Beam Bench requires WinUSB for device 1a86:5512. Change the driver, reconnect the controller, then refresh the USB list. Changing the driver may prevent vendor software from using the controller until its original driver is restored.',
    );
  });

  it('uses the stable galvo codes instead of exposing backend text', () => {
    expect(
      wrapBackendError('[galvo_output_may_be_active] The galvo job failed: the board did not answer.'),
    ).toBe(
      "The board did not confirm the stop. The laser may still be active. Use the machine's own stop, then reconnect.",
    );
    expect(
      wrapBackendError('[jcz_board_needs_firmware] the board at usb-bus-20-ports-1.3 is waiting'),
    ).toBe(
      'This board is waiting for firmware to be loaded into it. Beam Bench does not load firmware onto controller boards, so it cannot use this board.',
    );
    expect(wrapBackendError('[galvo_first_use_acknowledgement_required] detail')).toBe(
      'Read and accept the first-use warning for this galvo board before connecting.',
    );
  });

  it('explains that an unknown Ruida probe did not send motion', () => {
    expect(
      wrapBackendError(
        '[ruida_unknown_variant] Beam Bench found an unrecognized Ruida controller using read-only queries (card ID 0x1234).',
      ),
    ).toBe(
      'Beam Bench found a Ruida controller it does not yet recognize. No file or motion command was sent. Submit a bug report and include the controller model and firmware shown on its panel.',
    );
  });

  it('explains an inconclusive Ruida probe without exposing its backend detail', () => {
    expect(
      wrapBackendError(
        '[ruida_probe_inconclusive] Ruida adapter validation failed: reply timed out',
      ),
    ).toBe(
      'Beam Bench could not complete the read-only Ruida compatibility check. No file or motion command was sent. Check the network connection, then submit a bug report if it happens again.',
    );
    expect(
      wrapBackendError(
        '[ruida_usb_probe_inconclusive] Ruida USB adapter validation failed: reply timed out',
      ),
    ).toBe(
      'Beam Bench could not verify a Ruida controller on this USB serial port. No file or motion command was sent. Confirm the port, FTDI VCP serial driver, and power, or connect over Ethernet.',
    );
  });

  it('turns an oversized raster plan into actionable localized guidance', () => {
    expect(
      wrapBackendError(
        "Plan generation failed: Invalid planner settings: [raster_plan_too_complex] Image 'photo' creates more than 1000000 raster burn runs",
      ),
    ).toBe(
      'This image creates too many individual raster moves at its current size and DPI. Reduce the DPI or physical size, or choose a less fragmented image mode, then generate the preview again.',
    );
  });

  it('turns an oversized sliced depth image into localized guidance', () => {
    expect(
      wrapBackendError(
        'Plan generation failed: Invalid planner settings: [depth_map_too_large] This 3D Sliced image is too large to prepare. Use fewer passes, a wider line interval or a smaller size.',
      ),
    ).toBe(
      'This 3D Sliced image is too large to prepare. Use fewer passes, a wider line interval or a smaller size.',
    );
  });

  it('keeps internal safety markers out of user-facing warnings', () => {
    expect(
      wrapBackendError(
        '[emergency_stop_unconfirmed] Stop delivery was not confirmed. Use the physical stop.',
      ),
    ).toBe(
      'Operation failed: Stop delivery was not confirmed. Use the physical stop.',
    );
    expect(
      wrapBackendError(
        '[controller_connection_lost] Automatic controller rechecks failed.',
      ),
    ).toBe('Operation failed: Automatic controller rechecks failed.');
  });

  it('localizes DXF empty and partial import feedback', () => {
    expect(wrapBackendError('DXF import found no usable 2D vector geometry.')).toBe(
      'The DXF file contains no usable 2D vector geometry.',
    );
    expect(
      wrapBackendError(
        'DXF import found no usable 2D vector geometry. Unsupported or malformed entities: 1 POLYLINE.',
      ),
    ).toBe(
      'The DXF file contains no usable 2D vector geometry. Unsupported or malformed entities: 1 POLYLINE.',
    );
    expect(
      localizeImportWarning(
        'DXF import skipped unsupported or malformed entities: 1 TEXT.',
      ),
    ).toBe('Some DXF entities could not be imported: 1 TEXT.');
  });

  it('identifies the layer that needs review after importing a project', () => {
    expect(localizeImportWarning('[unsupported_sublayer] Layer 2 has an unknown operation. Review the layer before running.'))
      .toBe('Skipped an unknown operation on layer 2. Review the layer before running.');
    expect(localizeImportWarning('[galvo_settings_not_imported] Check frequency and pulse width on layer 10 before marking.'))
      .toBe('Check frequency and pulse width on layer 10 before marking.');
  });

  it('says which page of a project was imported', () => {
    expect(
      localizeImportWarning(
        '[project_pages_not_imported] This project has 3 pages. Only the page "Box "A"" was imported.',
      ),
    ).toBe(
      'This project has 3 pages. Only “Box "A"” was imported. To import another page, open the project in the app that made it, switch to that page, save it, then import it again.',
    );
  });

  it('says how many hidden layers of a PDF were left out', () => {
    expect(localizeImportWarning('[pdf_hidden_layers] 1 hidden PDF layer was left out.'))
      .toBe('1 hidden layer in this PDF was left out.');
    expect(localizeImportWarning('[pdf_hidden_layers] 3 hidden PDF layers were left out.'))
      .toBe('3 hidden layers in this PDF were left out.');
  });

  it('explains Mac network access, but never hides an unconfirmed stop', () => {
    const cause = 'connection failed: could not connect to 192.168.1.20:23: No route to host (os error 65)';
    const help =
      'Your Mac could not reach the laser. Check that the laser is on and connected to the same network. Then open System Settings > Privacy & Security > Local Network and make sure Beam Bench is turned on.';
    expect(wrapBackendError(`transport error: ${cause}`)).toBe(help);
    expect(wrapBackendError(`[ruida_probe_inconclusive] Ruida adapter validation failed: ${cause}`)).toBe(help);
    for (const detail of [
      `[emergency_stop_unconfirmed] ${cause}`,
      `Emergency Stop failed: [emergency_stop_unconfirmed] ${cause}`,
      `[aliencell_physical_stop_required] ${cause}`,
      `Stop unconfirmed: ${cause}`,
    ]) {
      expect(wrapBackendError(detail)).not.toContain('Privacy & Security');
    }
    // The same number means something else on other systems.
    expect(wrapBackendError('Network access is denied. (os error 65)')).not.toContain('Privacy & Security');
  });

  it('translates connection failures and never shows their tags', () => {
    const writeFailure = wrapBackendError(
      'Operation failed: [serial_status_write_failed] Beam Bench opened COM3 at 115200 baud but could not send the GRBL status query. Reconnect the laser and check which serial port appears. (transport error: write failed: failed to write whole buffer)',
    );
    expect(writeFailure).toBe('Beam Bench opened COM3 but could not send the GRBL status query. Reconnect the laser and check which serial port appears.');
    const silent = wrapBackendError(
      '[serial_open_no_response] The serial port opened, but no supported controller replied. GRBL-family baud rates: 115200.',
    );
    expect(silent).toContain('No data came back');
    expect(silent).not.toContain('driver');
    expect(silent).not.toContain('[');
    const unknown = wrapBackendError(
      'Operation failed: [serial_protocol_unrecognized] The serial port returned data, but no supported controller protocol was recognized.',
    );
    expect(unknown).toContain('did not recognize its controller');
    expect(unknown).not.toContain('[');
    expect(wrapBackendError('[network_grbl_no_status] The network controller did not return a GRBL status report: no response bytes were received')).toContain(
      'did not answer as a GRBL laser',
    );
    const firing = wrapBackendError(
      'Operation failed: [controller_output_active] Controller reported active output during the compatibility handshake; switch the laser off and on before connecting',
    );
    expect(firing).toContain('Switch the laser off and on again');
    expect(firing).not.toContain('[');
    expect(wrapBackendError('[controller_output_unconfirmed] Motion blocked')).toContain('enabled at zero power');
    const busy = wrapBackendError(
      '[controller_busy_on_connect] Controller reported Run during the compatibility handshake; stop the machine before connecting',
    );
    expect(busy).toContain('The laser is busy');
    expect(busy).not.toContain('[');
    const paused = wrapBackendError(
      'Operation failed: [controller_paused_on_connect] Controller reported Hold during the compatibility handshake.',
    );
    expect(paused).toContain('The laser is paused');
    expect(paused).toContain('reconnect when the laser is idle');
    expect(paused).not.toContain('wait for it to finish');
    expect(wrapBackendError('[no_active_machine_profile] No active machine profile')).toBe(
      'No machine is set up yet. Add or select a machine profile first.',
    );
  });

  it('never shows an unknown leading tag', () => {
    expect(wrapBackendError('[some_new_code] Something failed.')).toBe(
      'Operation failed: Something failed.',
    );
  });

  it('shows raster overscan export errors in the display unit', () => {
    useAppStore.setState({ settings: { display_unit: 'inches' } as AppSettings });
    const message = wrapBackendError(
      '[raster_motion_off_bed] Raster motion spans -12.7 to 254.0mm on the 0 to 254mm X axis (12.7mm of overscan and scanning offset beyond the burn area). Reduce overscan or move the design further from the bed edge.',
    );
    expect(message).toContain('-0.5 to 10 in on the 0 to 10 in X axis');
    expect(message).toContain('add 0.5 in');
    useAppStore.setState({ settings: null });
  });

  it('gives safety guidance in the user language', async () => {
    await i18n.changeLanguage('de');
    const message = wrapBackendError('[emergency_stop_unconfirmed] Controller did not confirm the stop.');
    expect(message).toContain('Not-Aus');
    expect(message).toContain('Controller did not confirm the stop.');
    await i18n.changeLanguage('en');
  });
});

const REPORTED_MESSAGE_CODES = [
  'no_active_machine_profile',
  'image_layer_images_only',
  'images_need_image_layer',
  'machine_zero_requires_home',
  'absolute_move_requires_home',
  'absolute_move_homing_disabled',
  'no_enabled_output_to_position',
  'user_origin_not_set',
  'current_position_unavailable',
  'frame_trace_too_many_shapes',
  'frame_trace_galvo_only',
  'frame_no_artwork',
  'frame_nothing_selected',
  'frame_not_running',
  'network_grbl_no_status',
  'controller_output_unconfirmed',
  'controller_output_active',
  'controller_busy_on_connect',
  'controller_paused_on_connect',
  'machine_not_idle',
  'machine_not_connected',
  'machine_session_not_ready',
  'object_not_vector',
  'click_too_far_from_path',
  'remote_mode_local_control',
  'camera_not_found',
  'camera_permission_denied',
  'pdf_page_geometry_unsupported',
  'pdf_encrypted',
];

describe('the most reported messages', () => {
  it.each(SUPPORTED_LOCALES)('are translated by their code in %s', async (locale) => {
    const previousLanguage = i18n.language;
    try {
      await i18n.changeLanguage(locale);
      for (const code of REPORTED_MESSAGE_CODES) {
        const translated = wrapBackendError(`Error: [${code}] Backend diagnostic detail`);
        expect(translated, code).toBe(i18n.t(`errors.${code}`));
        expect(translated, code).not.toContain('Backend diagnostic detail');
        expect(translated, code).not.toContain(`[${code}]`);
        if (locale !== 'en') {
          expect(translated, code).not.toBe(i18n.t(`errors.${code}`, { lng: 'en' }));
        }
      }
      const operator = wrapBackendError(
        "PDF import failed: [pdf_unsupported_operator] PDF drawing operator 'sh' cannot be preserved. Convert text to paths and flatten unsupported effects before importing.",
      );
      expect(operator).toBe(i18n.t('errors.pdf_unsupported_operator', { operator: 'sh' }));
      expect(operator).toContain('sh');
      expect(operator).not.toMatch(/\{operator\}/);
      if (locale !== 'en') {
        expect(i18n.getResource(locale, 'translation', 'errors.pdf_unsupported_operator')).not.toBe(
          i18n.getResource('en', 'translation', 'errors.pdf_unsupported_operator'),
        );
      }
    } finally {
      await i18n.changeLanguage(previousLanguage);
    }
  });

  it('finds the code wherever the backend put it in the sentence', () => {
    expect(
      wrapBackendError('Operation failed: PDF import failed: [pdf_encrypted] Encrypted PDFs are not supported.'),
    ).toBe(i18n.t('errors.pdf_encrypted'));
    expect(localizePdfImportError('PDF import failed: [pdf_page_geometry_unsupported] PDF page rotation cannot be preserved.')).toBe(
      i18n.t('errors.pdf_page_geometry_unsupported'),
    );
  });
});

describe('instructions and faults', () => {
  const instruction = (detail: string) => isInstructionMessage(wrapBackendError(detail));

  it('treats a message that tells the user what to do next as an instruction', () => {
    for (const detail of [
      '[no_active_machine_profile] No active machine profile',
      '[image_layer_images_only] Image layers hold only raster objects',
      '[images_need_image_layer] Raster objects can only live on image layers',
      '[machine_zero_requires_home] Home the machine again to establish a verified return position',
      '[absolute_move_requires_home] Absolute machine-coordinate moves require homing in the current session first',
      '[absolute_move_homing_disabled] Absolute machine-coordinate moves require homing, but controller homing is disabled ($22=0)',
      '[no_enabled_output_to_position] The project has no enabled output to position',
      '[user_origin_not_set] User Origin is selected, but no user origin has been set.',
      '[current_position_unavailable] Current Position requires a connected machine with a reported work position.',
      '[machine_not_idle] Jog requires an idle machine. Current run state is Jog.',
      '[machine_not_connected] No active machine session',
      '[machine_session_not_ready] Go requires a ready machine session. Current session state is Alarm; unlock or reconnect before moving.',
      '[object_not_vector] Object is not a vector type',
      '[click_too_far_from_path] Click is too far from the path edge',
      '[remote_mode_local_control] Use the remote host controls in the Laser panel while remote mode is selected.',
      '[camera_permission_denied] Camera permission denied.',
      '[raster_plan_too_complex] This image creates too many raster moves.',
      '[raster_motion_off_bed] Raster motion spans -12.7 to 254.0mm on the 0 to 254mm X axis (12.7mm of overscan and scanning offset beyond the artwork)',
    ]) {
      expect(instruction(detail), detail).toBe(true);
    }
  });

  it('keeps anything that may be a fault reportable', () => {
    for (const detail of [
      '[network_grbl_no_status] The network controller did not return a GRBL status report: timeout',
      '[controller_output_active] Controller reported active output during the compatibility handshake',
      '[controller_busy_on_connect] Controller reported Run during the compatibility handshake',
      '[controller_paused_on_connect] Controller reported Hold during the compatibility handshake',
      '[camera_not_found] Camera not found.',
      "PDF import failed: [pdf_unsupported_operator] PDF drawing operator 'sh' cannot be preserved.",
      '[pdf_page_geometry_unsupported] PDF page rotation cannot be preserved.',
      '[pdf_encrypted] Encrypted PDFs are not supported.',
      '[serial_port_unavailable] Could not open COM3: access denied',
      '[emergency_stop_unconfirmed] Beam Bench could not confirm the stop',
      '[settings_save_failed] could not write settings',
      'transport error: write failed: failed to write whole buffer',
      'Something nobody has seen before',
    ]) {
      expect(instruction(detail), detail).toBe(false);
    }
  });

  it('does not mistake unrelated text for an instruction', () => {
    expect(isInstructionMessage('Operation failed: boom')).toBe(false);
    expect(isInstructionMessage('')).toBe(false);
  });
});

describe('manual serial connection messages', () => {
  it.each(SUPPORTED_LOCALES)('are translated in %s', async (locale) => {
    const previousLanguage = i18n.language;
    try {
      await i18n.changeLanguage(locale);
      const silent = wrapBackendError(
        '[manual_connect_no_status] COM7 opened at 57600 baud, but the controller did not send a GRBL status report.',
      );
      expect(silent).toBe(i18n.t('errors.manual_connect_no_status', { port: 'COM7', baud: '57600' }));
      expect(silent).toContain('COM7');
      expect(silent).toContain('57600');
      const partial = wrapBackendError('[serial_data_no_status] COM7 opened at 57600 baud. Data arrived without a valid GRBL status.');
      expect(partial).toBe(i18n.t('errors.serial_data_no_status', { port: 'COM7', baud: '57600' }));
      expect(partial).toContain('GRBL');
      expect(partial).not.toBe(silent);
      // A silent controller may be a fault: it stays reportable.
      expect(isInstructionMessage(silent)).toBe(false);

      const unconfirmed = wrapBackendError(
        '[manual_connect_power_scale_unconfirmed] The machine profile "Shop" sends power as S0 to S1000, but S255 was confirmed.',
      );
      expect(unconfirmed).toBe(i18n.t('errors.manual_connect_power_scale_unconfirmed'));
      expect(isInstructionMessage(unconfirmed)).toBe(true);
      if (locale !== 'en') {
        expect(unconfirmed).not.toBe(i18n.t('errors.manual_connect_power_scale_unconfirmed', { lng: 'en' }));
      }
    } finally {
      await i18n.changeLanguage(previousLanguage);
    }
  });
});

describe('a finished run of serial numbers', () => {
  it.each(SUPPORTED_LOCALES)('is explained with its last number in %s', async (locale) => {
    const previousLanguage = i18n.language;
    try {
      await i18n.changeLanguage(locale);
      const refused = wrapBackendError(
        'Error: [serial_range_done] The last serial number (-20) is done. Set a new next number or last number to continue.',
      );
      expect(refused).toBe(i18n.t('errors.serial_range_done', { last: '-20' }));
      expect(refused).toContain('-20');
      // The user set the last number: this is theirs to change, not a fault.
      expect(isInstructionMessage(refused)).toBe(true);
      if (locale !== 'en') {
        expect(refused).not.toBe(i18n.t('errors.serial_range_done', { last: '-20', lng: 'en' }));
      }
    } finally {
      await i18n.changeLanguage(previousLanguage);
    }
  });
});

describe('BSL handshake diagnostic codes', () => {
  it.each(['idle_pattern', 'running_pattern', 'm4_pattern_4e', 'm4_pattern_66', 'm4_pattern_6e'])('explains older boards with a %s pattern without hiding a stop warning', state => {
    const message = '[bsl_unexpected_reply] [bsl_short_12b_' + state + ']';
    expect(wrapBackendError(message)).toBe(i18n.t('errors.short_bsl'));
    expect(wrapBackendError('Stop unconfirmed: ' + message)).toContain('Stop unconfirmed');
  });

  it('keeps a rejection distinct from a recognized status or safety warning', () => {
    const message = '[bsl_unexpected_reply] [bsl_short_12b_refusal]';
    expect(wrapBackendError(message)).toBe(i18n.t('errors.short_bsl_refusal'));
    expect(wrapBackendError('Stop unconfirmed: ' + message)).toContain('Stop unconfirmed');
  });

  it('explains a laser that ignores requests for its settings files', () => {
    const shown = wrapBackendError('[bsl_file_timeout] The laser did not answer in time. [stage: close before lcsparam.cor]');
    expect(shown).toBe(i18n.t('errors.bsl_setup_receive_timeout'));
  });

  it.each([
    'bsl_status_timeout',
    'bsl_unexpected_reply',
    'bsl_state_unknown',
    'bsl_setup_send_timeout',
    'bsl_setup_receive_timeout',
  ])('localizes [%s] cleanly while keeping it reportable', (code) => {
    const shown = wrapBackendError(`[${code}] raw backend detail [endpoints: 02 out Bulk, 84 in Bulk]`);
    expect(shown).toBe(i18n.t(`errors.${code}`));
    expect(shown).not.toContain(`[${code}]`);
    expect(isInstructionMessage(shown)).toBe(false);
  });

  it.each([
    'Stop unconfirmed: [bsl_status_timeout] The laser did not answer the status request: timed out',
    'Stop unconfirmed: [bsl_state_unknown] Unrecognized activity',
    'Stop unconfirmed: [bsl_unexpected_reply] The laser answered, but not with a status reply',
    'Oscillator shutdown unconfirmed: [bsl_status_timeout] The laser did not answer the status request: timed out',
    'Oscillator shutdown unconfirmed: [bsl_unexpected_reply] The laser answered, but not with a status reply',
    'Stop was sent but its acknowledgement is uncertain. [bsl_status_timeout] timed out',
  ])('never hides critical stop or oscillator warnings behind BSL USB advice: %s', (raw) => {
    const wrapped = wrapBackendError(raw);
    const localized = localizeBackendMessage(raw);
    expect(wrapped).not.toBe(i18n.t('errors.bsl_status_timeout'));
    expect(wrapped).not.toBe(i18n.t('errors.bsl_unexpected_reply'));
    expect(localized).not.toBe(i18n.t('errors.bsl_status_timeout'));
    expect(localized).not.toBe(i18n.t('errors.bsl_unexpected_reply'));
    expect(wrapped).not.toContain('[bsl_');
    expect(localized).not.toContain('[bsl_');
    const prefix = raw.split(':')[0];
    expect(wrapped).toContain(prefix.split(' [')[0]);
    expect(localized).toContain(prefix.split(' [')[0]);
  });

  it('keeps galvo_output_may_be_active and emergency_stop_unconfirmed ahead of embedded BSL codes', () => {
    const active = wrapBackendError(
      '[galvo_output_may_be_active] The galvo job failed: [bsl_status_timeout] timed out',
    );
    expect(active).toBe(i18n.t('errors.galvo_output_may_be_active'));

    const estop = wrapBackendError(
      '[emergency_stop_unconfirmed] Stop unconfirmed: [bsl_status_timeout] timed out',
    );
    expect(estop).toContain('Stop unconfirmed');
    expect(estop).not.toContain('[bsl_status_timeout]');
    expect(estop).not.toBe(i18n.t('errors.bsl_status_timeout'));
  });

  it.each([
    '[bsl_status_timeout] The laser did not answer the status request: timed out. Stop unconfirmed: [bsl_status_timeout] timed out',
    '[bsl_unexpected_reply] The laser answered, but not with a status reply. Stop unconfirmed: usb error',
    '[bsl_status_timeout] The laser did not answer the status request: timed out. Oscillator shutdown unconfirmed: timed out',
    '[bsl_unexpected_reply] The laser answered, but not with a status reply. Oscillator shutdown unconfirmed: unexpected reply',
  ])('never replaces trailing stop or oscillator shutdown warnings when BSL code comes first: %s', (raw) => {
    const wrapped = wrapBackendError(raw);
    const localized = localizeBackendMessage(raw);
    expect(wrapped).not.toBe(i18n.t('errors.bsl_status_timeout'));
    expect(wrapped).not.toBe(i18n.t('errors.bsl_unexpected_reply'));
    expect(localized).not.toBe(i18n.t('errors.bsl_status_timeout'));
    expect(localized).not.toBe(i18n.t('errors.bsl_unexpected_reply'));
    expect(wrapped).not.toContain('[bsl_');
    expect(localized).not.toContain('[bsl_');
    expect(wrapped).toMatch(/Stop unconfirmed|Oscillator shutdown unconfirmed/);
    expect(localized).toMatch(/Stop unconfirmed|Oscillator shutdown unconfirmed/);
  });
});

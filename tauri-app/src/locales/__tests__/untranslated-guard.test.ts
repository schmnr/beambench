import { describe, it, expect } from 'vitest';
import en from '../en.json';

// Locale bundles, discovered dynamically (adding/removing a locale affects this test).
const bundles = (
  import.meta as ImportMeta & {
    glob?: (p: string, o: { eager: true; import: 'default' }) => Record<string, unknown>;
  }
).glob!('../*.json', { eager: true, import: 'default' });

function flatten(obj: unknown, prefix = '', out: Record<string, string> = {}): Record<string, string> {
  if (typeof obj !== 'object' || obj === null) return out;
  for (const [k, v] of Object.entries(obj as Record<string, unknown>)) {
    const path = prefix ? `${prefix}.${k}` : k;
    if (typeof v === 'string') out[path] = v;
    else flatten(v, path, out);
  }
  return out;
}

const english = flatten(en);

/**
 * A value counts as prose that should be translated when it has a space and
 * at least four letters. Single words and short codes ("Laser", "X", "mm")
 * are not checked.
 */
function isProse(value: string): boolean {
  return /\s/.test(value) && (value.match(/\p{L}/gu) ?? []).length >= 4;
}

/**
 * Single-word labels are checked only when listed here: the Move panel, the
 * Laser panel, the selection UI and the Devices dialog. A general rule would
 * flag words that are genuinely the same in many languages.
 */
const SINGLE_WORD_KEYS = [
  'panels.move.manage',
  'panels.move.feed_mm_min',
  'panels.move.jog',
  'panels.move.banner_alarm_title',
  'selection.object',
  'selection.layer',
  'selection.group',
  'selection.canvas',
  'selection.topmost',
  'selection.mode_replace',
  'selection.mode_add',
  'selection.mode_toggle',
  'selection.mode_remove',
  'controller_choice.controller',
  'controller_choice.transport',
  'controller_choice.network_host',
  'controller_choice.option_auto',
  'controller_choice.galvo_source_diode',
  'controller_choice.galvo_source_fiber',
  'dialog.device_settings.tab_machine',
  'dialog.device_settings.port',
  'dialog.device_settings.state_alarm',
  'dialog.device_settings.state_error',
  'dialog.device_settings.homing',
  'dialog.device_settings.offset',
  'dialog.device_settings.scan',
  'dialog.device_settings.bsl_focus',
  'dialog.device_settings.bsl_setup_name',
  'dialog.device_settings.bsl_setup_lift',
  'dialog.device_settings.name',
  'dialog.device_settings.firmware',
  'dialog.device_settings.streaming',
  'panels.machine.connection.port',
  'panels.machine.connection.state.alarm',
  'panels.machine.connection.state.error',
  'panels.machine.laser.anchor.center',
  'panels.machine.laser.connection.alarm',
  'panels.machine.laser.connection.error',
  'panels.machine.laser.direction',
  'panels.machine.laser.section_job',
  'panels.machine.laser.section_placement',
  'panels.machine.laser.frame_mode_hull',
  'panels.machine.laser.frame_mode_rect',
  'panels.machine.laser.home',
  'panels.machine.laser.optimization',
  'panels.machine.laser.output',
  'panels.machine.laser.pause',
  'panels.machine.laser.start',
  'panels.machine.laser.stop',
  'panels.machine.laser.tolerance_mm',
  'panels.machine.panel.anchor.center',
  'panels.machine.panel.scan',
  'panels.machine.panel.camera',
  'panels.machine.panel.connection.alarm',
  'panels.machine.panel.connection.error',
  'panels.machine.jog.home',
  'menus.machine.home',
];
const singleWordKeys = new Set(SINGLE_WORD_KEYS);

/** Checked keys: prose by the rule above, or a listed single-word label. */
function isChecked(key: string): boolean {
  return isProse(english[key] ?? '') || singleWordKeys.has(key);
}

/** Identical to English, ignoring case ("Origin and Finish" still counts). */
function sameAsEnglish(value: string | undefined, key: string): boolean {
  return value !== undefined && value.toLowerCase() === english[key]?.toLowerCase();
}

/**
 * Keys that deliberately stay identical to English in every locale that keeps
 * them so, each with a one-word reason: product, controller and protocol
 * names, units, G-code words and file types, or a value made only of
 * placeholders and symbols. Controller options keep the "(Experimental)"
 * support label in English everywhere, like the preset descriptions do.
 */
const ALLOWED_EVERYWHERE: Record<string, string> = {
  'connected_library.account': 'product',
  'printcutcarve_library.account': 'product',
  'dialog.welcome.photo_converter_name': 'product',
  'dialog.welcome.vector_studio_name': 'product',
  'file_dialogs.filter_adobe_illustrator': 'filetype',
  'dialog.about.target_line': 'placeholders',
  'panels.layers.additional_entries': 'placeholders',
  'panels.move.saved_position_summary': 'placeholders',
  'status.cursor_position': 'placeholders',
  'toolbars.modifiers.radius_with_unit': 'unit',
  'dialog.camera_alignment.rmse': 'unit',
  'dialog.camera_calibration.rmse': 'unit',
  'controller_choice.option_fluidnc': 'controller',
  'controller_choice.option_grblhal': 'controller',
  'controller_choice.option_laserpecker': 'controller',
  'controller_choice.option_xtool_d1': 'controller',
  'controller_choice.option_xtool_v2': 'controller',
  'controller_choice.option_marlin': 'controller',
  'controller_choice.option_snapmaker': 'controller',
  'controller_choice.option_smoothieware': 'controller',
  'controller_choice.option_ruida': 'controller',
  'controller_choice.option_lihuiyu': 'controller',
  'controller_choice.option_jcz_galvo': 'controller',
  'controller_choice.option_aliencell_wifi': 'controller',
  'dialog.barcode.type_code128': 'symbology',
  'dialog.barcode.type_code39': 'symbology',
  'dialog.barcode.type_code93': 'symbology',
};

/**
 * Per-locale identicals: the wording is genuinely the same in that language.
 */
const ALLOWED_BY_LOCALE: Record<string, Record<string, string>> = {
  'cs': {
    'panels.machine.status.spindle_label': 'same',
    'dialog.preflight.messages.segment_count_one': 'same',
    'dialog.camera_calibration.ref_x': 'same',
    'dialog.camera_calibration.ref_y': 'same',
    'dialog.focus_test.z_min': 'same',
    'dialog.focus_test.z_max': 'same',
    'dialog.material_test.min_with_unit': 'same',
    'dialog.material_test.max_with_unit': 'same',
    'dialog.device_settings.port': 'same',
    'panels.machine.connection.port': 'same',
    'dialog.device_settings.state_alarm': 'same',
    'panels.machine.connection.state.alarm': 'same',
    'panels.move.banner_alarm_title': 'same',
    'panels.machine.laser.connection.alarm': 'same',
    'panels.machine.panel.connection.alarm': 'same',
    'dialog.device_settings.firmware': 'same',
    'panels.machine.laser.tolerance_mm': 'same',
    'dialog.device_settings.bsl_setup_default_name': 'same',
  },
  'da': {
    'menus.arrange.jog_laser': 'same',
    'controller_choice.option_xtool_m1': 'same',
    'panels.machine.status.spindle_label': 'same',
    'dialog.offset.side_a': 'same',
    'dialog.offset.side_b': 'same',
    'dialog.boolean_assistant.subtract_template': 'same',
    'dialog.preflight.messages.segment_count_one': 'same',
    'dialog.camera_calibration.ref_x': 'same',
    'dialog.camera_calibration.ref_y': 'same',
    'dialog.camera_calibration.rotation': 'same',
    'dialog.camera_alignment.rotation': 'same',
    'dialog.focus_test.z_min': 'same',
    'panels.measurement.radius_x': 'same',
    'panels.measurement.radius_y': 'same',
    'panels.measurement.diameter_x': 'same',
    'panels.measurement.diameter_y': 'same',
    'panels.variable_text.csv_batch': 'same',
    'panels.move.default_position_name': 'same',
    'panels.machine.camera.overlay_status': 'same',
    'controller_choice.controller': 'same',
    'panels.move.jog': 'same',
    'controller_choice.galvo_source_diode': 'same',
    'controller_choice.galvo_source_fiber': 'same',
    'menus.machine.start_job': 'same',
    'dialog.device_settings.port': 'same',
    'panels.machine.connection.port': 'same',
    'dialog.device_settings.state_alarm': 'same',
    'panels.machine.connection.state.alarm': 'same',
    'panels.move.banner_alarm_title': 'same',
    'panels.machine.laser.connection.alarm': 'same',
    'panels.machine.panel.connection.alarm': 'same',
    'dialog.device_settings.firmware': 'same',
    'dialog.device_settings.streaming': 'same',
    'panels.move.stop_jog': 'same',
    'panels.machine.laser.section_job': 'same',
    'panels.machine.laser.output': 'same',
    'panels.machine.laser.pause': 'same',
    'panels.machine.laser.start': 'same',
    'panels.machine.laser.stop': 'same',
    'panels.machine.laser.tolerance_mm': 'same',
  },
  'de': {
    'controller_choice.option_xtool_m1': 'same',
    'panels.machine.status.spindle_label': 'same',
    'dialog.barcode.label_template': 'same',
    'dialog.boolean_assistant.subtract_template': 'same',
    'dialog.camera_calibration.rotation': 'same',
    'dialog.camera_alignment.rotation': 'same',
    'dialog.focus_test.z_min': 'same',
    'dialog.focus_test.z_max': 'same',
    'panels.measurement.radius_x': 'same',
    'panels.measurement.radius_y': 'same',
    'panels.move.default_position_name': 'same',
    'panels.machine.camera.overlay_status': 'same',
    'controller_choice.controller': 'same',
    'controller_choice.network_host': 'same',
    'panels.move.jog': 'same',
    'controller_choice.galvo_source_diode': 'same',
    'dialog.preflight.messages.segment_count_one': 'same',
    'dialog.about.build_line': 'same',
    'dialog.device_settings.port': 'same',
    'panels.machine.connection.port': 'same',
    'dialog.device_settings.state_alarm': 'same',
    'panels.machine.connection.state.alarm': 'same',
    'panels.move.banner_alarm_title': 'same',
    'panels.machine.laser.connection.alarm': 'same',
    'panels.machine.panel.connection.alarm': 'same',
    'dialog.device_settings.bsl_setup_name': 'same',
    'dialog.device_settings.name': 'same',
    'dialog.device_settings.firmware': 'same',
    'dialog.device_settings.streaming': 'same',
    'panels.machine.laser.pause': 'same',
  },
  'es-419': {
    'dialog.camera_calibration.ref_x': 'same',
    'dialog.camera_calibration.ref_y': 'same',
    'panels.move.default_position_name': 'same',
    'controller_choice.network_host': 'same',
    'dialog.device_settings.state_error': 'same',
    'panels.machine.connection.state.error': 'same',
    'panels.machine.laser.connection.error': 'same',
    'panels.machine.panel.connection.error': 'same',
    'dialog.device_settings.firmware': 'same',
  },
  'es-ES': {
    'dialog.camera_calibration.ref_x': 'same',
    'dialog.camera_calibration.ref_y': 'same',
    'panels.move.default_position_name': 'same',
    'controller_choice.network_host': 'same',
    'dialog.device_settings.state_error': 'same',
    'panels.machine.connection.state.error': 'same',
    'panels.machine.laser.connection.error': 'same',
    'panels.machine.panel.connection.error': 'same',
    'dialog.device_settings.firmware': 'same',
  },
  'fi': {
    'panels.machine.status.spindle_label': 'same',
    'dialog.focus_test.z_min': 'same',
    'dialog.material_test.min_with_unit': 'same',
  },
  'fr': {
    'dialog.preflight.messages.segment_count_one': 'same',
    'dialog.preflight.messages.segment_count_other': 'same',
    'dialog.camera_calibration.point': 'same',
    'dialog.camera_calibration.image_x': 'same',
    'dialog.camera_calibration.image_y': 'same',
    'dialog.camera_alignment.point': 'same',
    'dialog.focus_test.z_min': 'same',
    'dialog.focus_test.z_max': 'same',
    'dialog.material_test.min_with_unit': 'same',
    'panels.properties.ratio_2': 'same',
    'panels.move.default_position_name': 'same',
    'warp_tool.four_points': 'same',
    'warp_tool.sixteen_points': 'same',
    'controller_choice.galvo_source_diode': 'same',
    'dialog.device_settings.tab_machine': 'same',
    'dialog.device_settings.port': 'same',
    'panels.machine.connection.port': 'same',
    'panels.machine.laser.direction': 'same',
    'panels.machine.laser.section_placement': 'same',
    'panels.machine.laser.pause': 'same',
  },
  'hu': {
    'dialog.camera_calibration.ref_x': 'same',
    'dialog.camera_calibration.ref_y': 'same',
    'dialog.focus_test.z_min': 'same',
    'dialog.focus_test.z_max': 'same',
    'dialog.material_test.min_with_unit': 'same',
    'dialog.material_test.max_with_unit': 'same',
    'dialog.device_settings.port': 'same',
    'panels.machine.connection.port': 'same',
    'dialog.device_settings.firmware': 'same',
  },
  'it': {
    'panels.machine.status.spindle_label': 'same',
    'dialog.focus_test.z_min': 'same',
    'dialog.focus_test.z_max': 'same',
    'dialog.material_test.min_with_unit': 'same',
    'panels.variable_text.csv_batch': 'same',
    'panels.move.default_position_name': 'same',
    'controller_choice.controller': 'same',
    'controller_choice.network_host': 'same',
    'dialog.device_settings.firmware': 'same',
    'dialog.device_settings.streaming': 'same',
  },
  'nb': {
    'controller_choice.option_xtool_m1': 'same',
    'panels.machine.status.spindle_label': 'same',
    'dialog.offset.side_a': 'same',
    'dialog.offset.side_b': 'same',
    'dialog.boolean_assistant.subtract_template': 'same',
    'dialog.preflight.messages.segment_count_one': 'same',
    'dialog.camera_calibration.ref_x': 'same',
    'dialog.camera_calibration.ref_y': 'same',
    'dialog.focus_test.z_min': 'same',
    'dialog.material_test.min_with_unit': 'same',
    'panels.measurement.radius_x': 'same',
    'panels.measurement.radius_y': 'same',
    'panels.measurement.diameter_x': 'same',
    'panels.measurement.diameter_y': 'same',
    'panels.variable_text.csv_batch': 'same',
    'panels.move.default_position_name': 'same',
    'controller_choice.galvo_source_diode': 'same',
    'controller_choice.galvo_source_fiber': 'same',
    'dialog.device_settings.port': 'same',
    'panels.machine.connection.port': 'same',
    'dialog.device_settings.state_alarm': 'same',
    'panels.machine.connection.state.alarm': 'same',
    'panels.move.banner_alarm_title': 'same',
    'panels.machine.laser.connection.alarm': 'same',
    'panels.machine.panel.connection.alarm': 'same',
    'dialog.device_settings.streaming': 'same',
    'panels.machine.laser.pause': 'same',
    'panels.machine.laser.start': 'same',
  },
  'nl': {
    'selection.object': 'same',
    'panels.machine.status.spindle_label': 'same',
    'dialog.boolean_assistant.subtract_template': 'same',
    'dialog.preflight.messages.segment_count_one': 'same',
    'dialog.camera_calibration.ref_x': 'same',
    'dialog.camera_calibration.ref_y': 'same',
    'dialog.focus_test.z_min': 'same',
    'dialog.focus_test.z_max': 'same',
    'dialog.camera_alignment.camera_x': 'same',
    'dialog.camera_alignment.camera_y': 'same',
    'dialog.material_test.min_with_unit': 'same',
    'panels.measurement.diameter_x': 'same',
    'panels.measurement.diameter_y': 'same',
    'panels.variable_text.csv_batch': 'same',
    'panels.move.default_position_name': 'same',
    'panels.machine.camera.overlay_status': 'same',
    'controller_choice.controller': 'same',
    'controller_choice.network_host': 'same',
    'selection.canvas': 'same',
    'controller_choice.galvo_source_diode': 'same',
    'controller_choice.galvo_source_fiber': 'same',
    'dialog.device_settings.tab_machine': 'same',
    'dialog.device_settings.state_alarm': 'same',
    'panels.machine.connection.state.alarm': 'same',
    'panels.move.banner_alarm_title': 'same',
    'panels.machine.laser.connection.alarm': 'same',
    'panels.machine.panel.connection.alarm': 'same',
    'dialog.device_settings.homing': 'same',
    'dialog.device_settings.bsl_focus': 'same',
    'dialog.device_settings.bsl_setup_lift': 'same',
    'dialog.device_settings.firmware': 'same',
    'panels.machine.laser.stop': 'same',
    'panels.machine.panel.camera': 'same',
    'status.connection.transport_open': 'same',
  },
  'pl': {
    'panels.machine.status.spindle_label': 'same',
    'dialog.boolean_assistant.subtract_template': 'same',
    'dialog.preflight.messages.segment_count_one': 'same',
    'dialog.focus_test.z_min': 'same',
    'controller_choice.network_host': 'same',
    'panels.move.jog': 'same',
    'dialog.device_settings.port': 'same',
    'panels.machine.connection.port': 'same',
    'dialog.device_settings.state_alarm': 'same',
    'panels.machine.connection.state.alarm': 'same',
    'panels.move.banner_alarm_title': 'same',
    'panels.machine.laser.connection.alarm': 'same',
    'panels.machine.panel.connection.alarm': 'same',
  },
  'pt-BR': {
    'panels.machine.status.spindle_label': 'same',
    'dialog.camera_calibration.ref_x': 'same',
    'dialog.camera_calibration.ref_y': 'same',
    'panels.move.default_position_name': 'same',
    'panels.machine.panel.discovery_counts': 'same',
    'controller_choice.network_host': 'same',
    'dialog.device_settings.firmware': 'same',
  },
  'sl': {
    'panels.machine.status.spindle_label': 'same',
    'dialog.boolean_assistant.subtract_template': 'same',
    'dialog.preflight.messages.segment_count_one': 'same',
    'dialog.camera_calibration.ref_x': 'same',
    'dialog.camera_calibration.ref_y': 'same',
    'dialog.focus_test.z_min': 'same',
    'dialog.device_settings.state_alarm': 'same',
    'panels.machine.connection.state.alarm': 'same',
    'panels.move.banner_alarm_title': 'same',
    'panels.machine.laser.connection.alarm': 'same',
    'panels.machine.panel.connection.alarm': 'same',
    'dialog.device_settings.bsl_setup_default_name': 'same',
  },
  'sv': {
    'panels.machine.status.spindle_label': 'same',
    'dialog.boolean_assistant.subtract_template': 'same',
    'dialog.preflight.messages.segment_count_one': 'same',
    'dialog.camera_calibration.ref_x': 'same',
    'dialog.camera_calibration.ref_y': 'same',
    'dialog.camera_calibration.rotation': 'same',
    'dialog.camera_alignment.rotation': 'same',
    'dialog.focus_test.z_min': 'same',
    'dialog.focus_test.z_max': 'same',
    'dialog.interval_test.cell_h': 'same',
    'dialog.material_test.cell_height': 'same',
    'dialog.material_test.min_with_unit': 'same',
    'dialog.material_test.max_with_unit': 'same',
    'panels.measurement.diameter_x': 'same',
    'panels.measurement.diameter_y': 'same',
    'panels.variable_text.csv_batch': 'same',
    'panels.move.default_position_name': 'same',
    'controller_choice.galvo_source_fiber': 'same',
    'dialog.device_settings.port': 'same',
    'panels.machine.connection.port': 'same',
    'dialog.device_settings.firmware': 'same',
    'dialog.device_settings.streaming': 'same',
  },
  'tr': {
    'dialog.camera_calibration.ref_x': 'same',
    'dialog.camera_calibration.ref_y': 'same',
    'dialog.focus_test.z_min': 'same',
    'dialog.material_test.min_with_unit': 'same',
    'panels.move.jog': 'same',
    'controller_choice.galvo_source_fiber': 'same',
    'dialog.device_settings.state_alarm': 'same',
    'panels.machine.connection.state.alarm': 'same',
    'panels.move.banner_alarm_title': 'same',
    'panels.machine.laser.connection.alarm': 'same',
    'panels.machine.panel.connection.alarm': 'same',
  },
};

const others = Object.keys(bundles)
  .filter((path) => !path.endsWith('/en.json'))
  .map((path) => [path.replace(/^.*\/(.+)\.json$/, '$1'), flatten(bundles[path])] as const);

function untranslated(locale: string, messages: Record<string, string>): string[] {
  const allowed = ALLOWED_BY_LOCALE[locale] ?? {};
  return Object.keys(english).filter(
    (key) =>
      sameAsEnglish(messages[key], key) &&
      isChecked(key) &&
      !(key in ALLOWED_EVERYWHERE) &&
      !(key in allowed),
  );
}

describe('untranslated labels guard', () => {
  it('covers every other locale', () => {
    expect(others.length).toBeGreaterThanOrEqual(22);
  });

  it.each(others)('%s has no prose left in English', (locale, messages) => {
    expect(untranslated(locale, messages)).toEqual([]);
  });

  it('lists only single-word keys that exist', () => {
    const wrong = SINGLE_WORD_KEYS.filter((key) => !(key in english) || /\s/.test(english[key]));
    expect(wrong).toEqual([]);
  });

  it('allow-list entries name real keys with a reason and are still needed', () => {
    const stale: string[] = [];
    for (const [key, reason] of Object.entries(ALLOWED_EVERYWHERE)) {
      expect(reason, key).toMatch(/^\S+$/);
      if (!(key in english)) stale.push(`missing key ${key}`);
      else if (!isChecked(key)) stale.push(`everywhere: ${key} is not checked`);
      else if (!others.some(([, messages]) => sameAsEnglish(messages[key], key))) stale.push(`everywhere: ${key}`);
    }
    for (const [locale, entries] of Object.entries(ALLOWED_BY_LOCALE)) {
      const messages = others.find(([code]) => code === locale)?.[1];
      if (!messages) {
        stale.push(`unknown locale ${locale}`);
        continue;
      }
      for (const [key, reason] of Object.entries(entries)) {
        expect(reason, `${locale} ${key}`).toMatch(/^\S+$/);
        if (key in ALLOWED_EVERYWHERE) stale.push(`${locale}: ${key} already allowed everywhere`);
        else if (!sameAsEnglish(messages[key], key) || !isChecked(key)) stale.push(`${locale}: ${key}`);
      }
    }
    expect(stale).toEqual([]);
  });
});

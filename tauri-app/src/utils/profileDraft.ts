import { DEFAULT_QUALITY_TEST_SETTINGS, type MachineProfile } from '../types/machine';

export type ProfileFieldUpdater = <K extends keyof MachineProfile>(
  field: K,
  value: MachineProfile[K],
) => void;

export type ProfilePatchUpdater = (patch: Partial<MachineProfile>) => void;

export function cloneProfile(profile: MachineProfile): MachineProfile {
  return {
    ...profile,
    ...(profile.galvo
      ? {
          galvo: {
            ...profile.galvo,
            sources: profile.galvo.sources.map((source) => ({ ...source })),
            ...(profile.galvo.z_axis ? { z_axis: { ...profile.galvo.z_axis } } : {}),
            ...(profile.galvo.io ? { io: { ...profile.galvo.io } } : {}),
            ...(profile.galvo.timing ? { timing: { ...profile.galvo.timing } } : {}),
            ...(profile.galvo.lens_slots
              ? {
                  lens_slots: profile.galvo.lens_slots.map((slot) => ({
                    ...slot,
                    pointer_offset_mm: [slot.pointer_offset_mm[0], slot.pointer_offset_mm[1]] as [
                      number,
                      number,
                    ],
                    pointer_scale_pct: [slot.pointer_scale_pct[0], slot.pointer_scale_pct[1]] as [
                      number,
                      number,
                    ],
                  })),
                }
              : {}),
          },
        }
      : {}),
    ...(profile.scanning_offsets
      ? { scanning_offsets: profile.scanning_offsets.map((entry) => ({ ...entry })) }
      : {}),
    ...(profile.gcode_sources
      ? { gcode_sources: profile.gcode_sources.map((source) => ({ ...source })) }
      : {}),
    ...(profile.custom_gcode_dialect
      ? { custom_gcode_dialect: { ...profile.custom_gcode_dialect } }
      : {}),
  };
}

/** Convert a persisted `MachineProfile` into an isolated editable form draft. */
export function profileToDraft(profile: MachineProfile): MachineProfile {
  return cloneProfile(profile);
}

/** Normalize an editable draft into a clean `MachineProfile` payload for saving. */
export function draftToProfileInput(
  draft: MachineProfile,
  initial?: MachineProfile | null,
  latest?: MachineProfile,
): MachineProfile {
  const normalized = cloneProfile(draft);
  // Calibration dialogs persist independently while this form stays open.
  // Keep a new calibration, including when a clear targeted an older one.
  if (initial?.id === draft.id && latest?.id === draft.id) {
    if (JSON.stringify(initial.camera_calibration) !== JSON.stringify(latest.camera_calibration)) {
      normalized.camera_calibration = latest.camera_calibration;
    }
    if (JSON.stringify(initial.camera_alignment) !== JSON.stringify(latest.camera_alignment)) {
      normalized.camera_alignment = latest.camera_alignment;
    }
    if (initial.selected_camera_id === draft.selected_camera_id) {
      normalized.selected_camera_id = latest.selected_camera_id;
      normalized.selected_camera_name = latest.selected_camera_name;
    }
  }
  if (normalized.selected_camera_id !== null) {
    const trimmed = normalized.selected_camera_id.trim();
    normalized.selected_camera_id = trimmed ? trimmed : null;
  }
  if (normalized.ruida_magic_key === 0x88) {
    normalized.ruida_magic_key = null;
  }
  return normalized;
}

/** Canonical factory for a brand-new custom machine profile draft. */
export function createNewProfileDraft(name: string): MachineProfile {
  return {
    id: crypto.randomUUID(),
    name,
    preset_id: null,
    preset_version: null,
    bed_width_mm: 400,
    bed_height_mm: 400,
    max_speed_mm_min: 3000,
    max_power_percent: 100,
    s_value_max: 1000,
    homing_enabled: true,
    default_baud_rate: 115200,
    firmware_type: 'GRBL',
    notes: '',
    origin: 'bottom_left',
    laser_offset_x: 0,
    laser_offset_y: 0,
    enable_laser_offset: false,
    swap_xy: false,
    selected_camera_id: null,
    camera_calibration: null,
    camera_alignment: null,
    job_checklist: false,
    frame_continuously: false,
    laser_on_when_framing: false,
    tab_pulse_width_ms: 0,
    cnc_machine: false,
    use_constant_power: false,
    emit_s_every_g1: false,
    grbl_raster_clustering: false,
    use_g0_for_overscan: true,
    air_assist_on_gcode: 'M7',
    air_assist_off_gcode: 'M9',
    air_assist_on_delay_ms: 0,
    job_header_gcode: '',
    job_footer_gcode: '',
    transfer_mode: 'buffered',
    serial_dtr_mode: 'auto',
    grbl_jog_mode: 'auto',
    preferred_default_origin: null,
    enable_dot_width: false,
    dot_width_mm: 0,
    enable_scanning_offset: false,
    scanning_offsets: [],
    supports_z_moves: false,
    z_move_feed_mm_min: 300,
    z_mode: 'relative_temporary',
    z_reverse_direction: false,
    optimize_z_moves: false,
    ruida_table_axis: 'disabled',
    ruida_magic_key: null,
    ruida_two_tubes: false,
    ruida_head2_offset_x_mm: 0,
    ruida_head2_offset_y_mm: 0,
    enable_laser_fire_button: false,
    default_fire_power_percent: 1,
    quality_test_settings: DEFAULT_QUALITY_TEST_SETTINGS,
  };
}

export function updateProfileDraftField<K extends keyof MachineProfile>(
  draft: MachineProfile,
  field: K,
  value: MachineProfile[K],
): MachineProfile {
  if (field === 'bed_width_mm' || field === 'bed_height_mm') {
    return { ...draft, grbl_use_controller_bed: false, [field]: value };
  }
  return { ...draft, [field]: value };
}

export function patchProfileDraft(
  draft: MachineProfile,
  patch: Partial<MachineProfile>,
): MachineProfile {
  return { ...draft, ...patch };
}

function normalizedRuidaMagicKey(key: number | null | undefined): number | null {
  return key == null || key === 0x88 ? null : key;
}

// The desktop omits default overrides when it serializes the saved profile,
// while selectors represent the same defaults with null or their default enum.
export function sameProfileSnapshot(draft: MachineProfile, saved?: MachineProfile): boolean {
  if (!saved) return false;
  const {
    speed_time_unit: a,
    serial_dtr_mode: dtrA,
    grbl_jog_mode: jogA,
    ruida_table_axis: tableAxisA,
    ruida_magic_key: magicKeyA,
    ruida_two_tubes: twoTubesA,
    ruida_head2_offset_x_mm: headXA,
    ruida_head2_offset_y_mm: headYA,
    custom_gcode_dialect: customDialectA,
    ...draftFields
  } = draft;
  const {
    speed_time_unit: b,
    serial_dtr_mode: dtrB,
    grbl_jog_mode: jogB,
    ruida_table_axis: tableAxisB,
    ruida_magic_key: magicKeyB,
    ruida_two_tubes: twoTubesB,
    ruida_head2_offset_x_mm: headXB,
    ruida_head2_offset_y_mm: headYB,
    custom_gcode_dialect: customDialectB,
    ...savedFields
  } = saved;
  return (
    (a ?? null) === (b ?? null) &&
    (dtrA ?? 'auto') === (dtrB ?? 'auto') &&
    (jogA ?? 'auto') === (jogB ?? 'auto') &&
    (tableAxisA ?? 'disabled') === (tableAxisB ?? 'disabled') &&
    normalizedRuidaMagicKey(magicKeyA) === normalizedRuidaMagicKey(magicKeyB) &&
    (twoTubesA ?? false) === (twoTubesB ?? false) &&
    (headXA ?? 0) === (headXB ?? 0) &&
    (headYA ?? 0) === (headYB ?? 0) &&
    JSON.stringify(customDialectA ?? null) === JSON.stringify(customDialectB ?? null) &&
    JSON.stringify(draftFields) === JSON.stringify(savedFields)
  );
}

export function isProfileDraftDirty(draft: MachineProfile, saved?: MachineProfile): boolean {
  return !sameProfileSnapshot(draft, saved);
}

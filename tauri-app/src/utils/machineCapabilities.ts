import type { JobProgress, ControllerModel, CustomGcodeBaseFlavor, DeviceCapabilities, MachineProfile } from '../types/machine';
import type { GalvoEntrySettings } from '../types/project';
import type { useMachineStore } from '../stores/machineStore';
import { acceptsPulseWidth, jobSource, maxPulseWidthNs } from './galvoSource';

export function relativeLiftBlocked(profile?: MachineProfile | null): boolean {
  const g = profile?.galvo;
  return profile?.preset_id === 'mecpow_x1_galvo' || !!g?.relative_lift_blocked ||
    (profile?.firmware_type?.toLowerCase() === 'bsl' && !!g?.other_bsl_machine &&
      !!g.g3_import && (g.sources?.length ?? 2) > 1);
}

// Only GRBL supplies a pause substate. Other drivers own their resume rules.
export function jobCanResume(progress: JobProgress | null | undefined): boolean {
  return progress?.state === 'paused' && (!progress.grbl_pause || progress.grbl_pause === 'ready');
}

type MachineState = Pick<ReturnType<typeof useMachineStore.getState>,
  'profiles' | 'activeProfileId' | 'connectionPreview' | 'runtimeControllerModel' | 'capabilities'>;

/** These presets require the named adapter even when a different serial
 * controller was previously saved. LP regular mode also uses this adapter
 * when switching back from the slide. */
export function presetSerialDriver(profile?: MachineProfile | null) {
  const firmware = profile?.firmware_type?.trim().toLowerCase();
  if (firmware === 'snapmaker' && profile?.preset_id?.startsWith('snapmaker_2_')) return firmware;
  if (firmware === 'smoothieware' && profile?.preset_id?.startsWith('k40_')) return firmware;
  if ((firmware === 'grbl' || firmware === 'laser_pecker') && profile?.preset_id?.startsWith('laserpecker_lp')) {
    return 'laser_pecker';
  }
  return undefined;
}

/** LX presets store GRBL as the firmware. A saved driver takes precedence over this default. */
export function laserPeckerLxTransport(profile?: MachineProfile | null) {
  const firmware = profile?.firmware_type?.trim().toLowerCase();
  if (firmware !== 'grbl' && firmware !== 'laser_pecker') return undefined;
  switch (profile?.preset_id) {
    case 'laserpecker_lx1':
    case 'laserpecker_lx1_max': return 'serial';
    case 'laserpecker_lx2': return 'network';
  }
}

/** Profile editors resolve the profile being edited. Connected actions also
 * need the driver's live capabilities. Never infer a controller from a beam color. */
export function machineCapabilities(
  profile?: MachineProfile | null,
  model?: ControllerModel | null,
  runtime?: Pick<DeviceCapabilities, 'can_pause_resume' | 'supports_rotary'> | null,
) {
  const firmware = profile?.firmware_type?.trim().toLowerCase().replace(/^(grbl|fluid)-/, '$1_') || undefined;
  const selection = profile?.connection_preference?.controller_selection;
  const savedDriver = selection?.mode === 'known_driver' ? selection.driver
    : selection?.mode === 'generic_grbl_compatible' ? 'grbl' : undefined;
  // Generic sessions without an identified model report 'unknown'. Prefer
  // an explicit profile in that case, while keeping unidentified devices unknown.
  const defaultDriver = laserPeckerLxTransport(profile) ? 'laser_pecker' : firmware;
  const profileDriver = firmware === 'lihuiyu' ? firmware : presetSerialDriver(profile) ?? savedDriver ?? defaultDriver;
  const driver = model && model !== 'unknown' ? model : profileDriver ?? model ?? undefined;
  const bsl = driver === 'bsl' || firmware === 'bsl';
  const jcz = ['jcz', 'jcz_galvo', 'jcz_lmc', 'ezcad2', 'ezcad2_lite'].includes(driver ?? '') ||
    ['jcz', 'jcz_galvo', 'jcz_lmc', 'ezcad2', 'ezcad2_lite'].includes(firmware ?? '');
  const xtoolV2 = driver === 'xtool_v2' || firmware === 'xtool_v2';
  const galvo = bsl || jcz || !!profile?.galvo;
  const galvoRotary = bsl || jcz;
  const grbl = !galvo && (driver == null ||
    ['grbl', 'fluid_nc', 'fluidnc', 'grbl_hal', 'grblhal', 'laser_pecker'].includes(driver));
  // LaserPecker shares the G-code dialect but has its own accessory modes.
  const genericAxes = grbl && driver !== 'laser_pecker';
  const acknowledgedGcode = !galvo && ['marlin', 'snapmaker', 'smoothieware'].includes(driver ?? '');
  const gcodeFlavor: CustomGcodeBaseFlavor | undefined = grbl ? 'grbl'
    : acknowledgedGcode ? (driver === 'smoothieware' ? 'smoothieware' : 'marlin') : undefined;
  const stationaryPower = driver !== 'smoothieware' &&
    (!profile?.custom_gcode_dialect?.enabled ||
      (gcodeFlavor === 'marlin' && profile.custom_gcode_dialect.base_flavor === 'marlin'));
  const lihuiyu = !galvo && (driver === 'lihuiyu' || driver === 'lihuiyu_m2_nano' || firmware === 'lihuiyu');
  const ruida = !galvo && (driver === 'ruida' || firmware === 'ruida');
  const rotaryAxisA = !galvo &&
    ['grbl_hal', 'grblhal', 'fluid_nc', 'fluidnc', 'marlin', 'smoothieware'].includes(driver ?? '');
  const source = (settings?: GalvoEntrySettings | null) => {
    const sources = profile?.galvo?.sources;
    return jobSource(settings?.source_id
      ? sources?.find(candidate => candidate.id === settings.source_id)
      : sources?.[0]);
  };
  const lift = profile?.galvo?.g3_lift_half_mm_pulses;
  const relativeLift = !relativeLiftBlocked(profile);
  const g3FocusLift = relativeLift && bsl && !profile?.rotary_enabled && !!profile?.galvo && !profile.galvo.other_bsl_machine &&
    profile.galvo.g3_z_axis_index === 1 && Number.isInteger(lift) &&
    Math.abs(lift!) >= 200 && Math.abs(lift!) <= 6400;
  // Generic motorized Z-axis is strictly for JCZ or non-G3 BSL profiles (never Gweike G3).
  const genericGalvoZProfile = relativeLift && !!profile?.galvo && (
    jcz || (bsl && (!!profile.galvo.other_bsl_machine || (!profile.galvo.g3_import && lift == null)))
  );
  const genericGalvoZ = genericGalvoZProfile && !!profile?.galvo?.z_axis?.enabled && !profile?.rotary_enabled;
  return {
    driver, galvo, bsl, jcz, xtoolV2, galvoRotary, grbl, lihuiyu, ruida, rotaryAxisA, source,
    xtoolV2Measure: xtoolV2 && !/(?:^|_)p2s?$/i.test((profile?.xtool_v2_model || profile?.preset_id || '').trim()),
    genericGalvoZProfile,
    genericGalvoZ,
    hardwareSetPower: lihuiyu,
    gcodeFlavor,
    layerPowerMode: grbl && !profile?.use_constant_power,
    galvoTiming: !xtoolV2,
    cylinderCorrection: !!profile?.galvo && !xtoolV2,
    // Only a calibrated G3 lift or an explicitly enabled generic galvo Z-axis can step focus during a job.
    focusStep: g3FocusLift || genericGalvoZ,
    powerStep: (settings?: GalvoEntrySettings | null) =>
      // An unconfigured profile must still display existing fractional values.
      bsl && source(settings)?.kind !== 'fiber' ? 0.01 : 1,
    // The connected controller says whether its jobs can be paused.
    pauseResume: runtime?.can_pause_resume === true,
    rotary: galvoRotary || (!galvo && (runtime?.supports_rotary ?? (genericAxes || acknowledgedGcode || ruida))),
    overscan: !galvo,
    rasterRamp: !galvo && driver !== 'lihuiyu' && firmware !== 'lihuiyu',
    perforation: !galvo,
    cutThrough: !galvo && !xtoolV2 && stationaryPower && (grbl || acknowledgedGcode || ruida),
    dotMode: (jcz && !bsl && !xtoolV2 && !profile?.rotary_enabled) || (!galvo && !xtoolV2 && stationaryPower && (grbl || acknowledgedGcode || ruida)),
    grayscale: !galvo || bsl || jcz,
    depthMap: galvo || (genericAxes && driver != null),
    zOffset: bsl || (!galvo && profile?.supports_z_moves === true &&
      (!ruida || (!!profile.ruida_table_axis && profile.ruida_table_axis !== 'disabled' && !profile.rotary_enabled))),
    acceptsRecipe(settings?: GalvoEntrySettings | null) {
      if (!settings || !profile) return true;
      const selected = source(settings);
      if (!selected) return false;
      const { frequency_khz: frequency, pulse_width_ns: width } = settings;
      if (width == null && selected.kind === 'fiber' && selected.g3_laser_mode === 3) {
        const inherited = selected.pulse_widths_ns?.[0] ?? selected.g3_pen_pulses?.mopa_width_ns;
        if (inherited != null && inherited > maxPulseWidthNs(frequency ?? selected.default_frequency_khz)) return false;
      }
      return (frequency == null || (frequency >= (selected.frequency_khz_min ?? 0)
        && frequency <= (selected.frequency_khz_max ?? Infinity)))
        && (width == null || acceptsPulseWidth(profile.galvo, selected, width, frequency));
    },
  };
}

/** Use primitive selections with the machine store to keep snapshots stable. */
export function activeCapabilities(state: MachineState) {
  const profile = state.profiles?.find(p => p.id === state.activeProfileId);
  return machineCapabilities(profile, state.connectionPreview ? null : state.runtimeControllerModel, state.capabilities);
}

export const supportsPause = (state: MachineState) => activeCapabilities(state).pauseResume;

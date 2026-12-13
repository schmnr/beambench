import type { ControllerModel, MachineProfile } from '../types/machine';
import type { useMachineStore } from '../stores/machineStore';

type MachineState = Pick<ReturnType<typeof useMachineStore.getState>,
  'profiles' | 'activeProfileId' | 'connectionPreview' | 'runtimeControllerModel'>;

/** A profile's commands describe G-code output only. Ruida encodes air in
 * the job itself. Native galvo lists have no layer air command. */
export function airAssistMode(
  profile?: MachineProfile | null,
  model?: ControllerModel | null,
): 'gcode' | 'native' | 'incompatible' | 'none' {
  const firmware = profile?.firmware_type?.trim().toLowerCase();
  if (profile?.galvo || firmware === 'bsl') return 'none';
  const selection = profile?.connection_preference?.controller_selection;
  const savedDriver = selection?.mode === 'known_driver' ? selection.driver
    : selection?.mode === 'generic_grbl_compatible' ? 'grbl' : undefined;
  const driver = model ?? savedDriver ?? firmware;
  switch (driver) {
    case 'xtool_d1':
    case 'xtool_d1_pro':
      // This compiler refuses even a saved flag from another machine.
      return 'incompatible';
    case 'ruida':
      return 'native';
    case undefined: // Editing without a machine retains the generic G-code controls.
    case 'grbl':
    case 'fluid_nc':
    case 'fluidnc':
    case 'grbl_hal':
    case 'grblhal':
    case 'laser_pecker':
    case 'marlin':
    case 'snapmaker':
    case 'smoothieware':
      return 'gcode';
    default:
      return 'none';
  }
}

export function layerAirAssist(state: MachineState): 'toggle' | 'clear' | 'hidden' {
  const profile = state.profiles?.find((p) => p.id === state.activeProfileId);
  const mode = airAssistMode(profile, state.connectionPreview ? null : state.runtimeControllerModel);
  if (mode === 'native') return 'toggle';
  if (mode === 'incompatible') return 'clear';
  if (mode === 'none') return 'hidden';
  // Old profiles omit the fields and inherit the emitter's defaults. Explicit
  // blanks disable automatic air until the user configures both commands.
  const on = (profile?.air_assist_on_gcode ?? 'M7').trim();
  const off = (profile?.air_assist_off_gcode ?? 'M9').trim();
  if (on && off) return 'toggle';
  // A partial pair can still emit one command. Let users remove an
  // inherited flag without offering to enable a broken pair.
  return on || off ? 'clear' : 'hidden';
}

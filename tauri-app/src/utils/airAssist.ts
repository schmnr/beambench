import { machineCapabilities } from './machineCapabilities';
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
  const { galvo, driver } = machineCapabilities(profile, model);
  if (galvo) return 'none';
  switch (driver) {
    case 'xtool_d1':
    case 'xtool_d1_pro':
      // This compiler refuses even a saved flag from another machine.
      return 'incompatible';
    case 'ruida':
    case 'trocen':
    case 'topwisdom':
      return 'native';
    case 'xtool_v2': {
      const model = (profile?.xtool_v2_model ?? profile?.preset_id ?? '').toLowerCase();
      return /(?:^|_)(?:p2|p2s|p3|x1)$/.test(model) ? 'native' : 'none';
    }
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

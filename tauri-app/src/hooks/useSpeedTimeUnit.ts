import { useAppStore } from '../stores/appStore';
import { useMachineStore } from '../stores/machineStore';
import type { MachineProfile } from '../types/machine';
import { normalizeSpeedTimeUnit } from '../utils/speedUnits';

export function useSpeedTimeUnit(draft?: MachineProfile | null) {
  const global = useAppStore(s => s.settings?.speed_time_unit);
  const active = useMachineStore(s => s.profiles?.find(p => p.id === s.activeProfileId)?.speed_time_unit);
  return normalizeSpeedTimeUnit((draft === undefined ? active : draft?.speed_time_unit) ?? global);
}

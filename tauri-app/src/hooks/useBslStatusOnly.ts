import { useEffect, useState } from 'react';
import { LASER_CATALOG_UPDATED } from '../services/laserCatalog';
import { machineService } from '../services/machineService';
import type { MachineProfile } from '../types/machine';
import { bslStatusOnlyPreset, bslStatusOnlyProfile } from '../utils/galvoSource';

/** A signed catalog update can identify a restricted model even when an
 * existing board import described its source as fiber. Keep controls off
 * until the active preset has been checked. */
export function useBslStatusOnly(profile: MachineProfile | null) {
  const blocked = !!profile && bslStatusOnlyProfile(profile);
  const id = !blocked && profile?.firmware_type.toLowerCase() === 'bsl' ? profile.preset_id : null;
  const [checked, setChecked] = useState<{ id: string; restricted: boolean } | null>(null);
  useEffect(() => {
    if (!id) return;
    let revision = 0;
    async function check() {
      const request = ++revision;
      setChecked(null);
      try {
        const presets = await machineService.getMachineProfilePresets();
        const preset = presets.find(p => p.id === id);
        if (request === revision && id) {
          setChecked({ id, restricted: !!preset && bslStatusOnlyPreset(preset) });
        }
      } catch {
        // Keep the connection status-only when the catalog cannot be read.
      }
    }
    void check();
    window.addEventListener(LASER_CATALOG_UPDATED, check);
    return () => {
      revision++;
      window.removeEventListener(LASER_CATALOG_UPDATED, check);
    };
  }, [id]);
  if (blocked) return 'restricted';
  if (!id) return false;
  if (checked?.id !== id) return 'pending';
  return checked.restricted && 'restricted';
}

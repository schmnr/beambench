import { useEffect, useState } from 'react';
import { projectService } from '../services/projectService';
import type { MachineProfile } from '../types/machine';
import type { CylinderStatus, Project } from '../types/project';

/**
 * The open project's cylinder correction on a galvo laser: the usable reach,
 * where its centre line lies and how far the artwork goes. Null while the
 * correction is off, with no galvo laser, or until the first answer arrives.
 */
export function useCylinderStatus(
  project: Project | null | undefined,
  profile: MachineProfile | null | undefined,
): CylinderStatus | null {
  const [status, setStatus] = useState<CylinderStatus | null>(null);
  const cylinder = project?.cylinder_correction;
  const galvo = profile?.galvo;
  const enabled = cylinder?.enabled === true && galvo != null;
  const diameter = cylinder?.diameter_mm;
  const axis = cylinder?.axis;
  const concave = cylinder?.concave;
  const mirror = galvo?.mirror_distance_mm ?? null;
  const fieldWidth = galvo?.field_width_mm;
  const fieldHeight = galvo?.field_height_mm;
  const objects = project?.objects;
  const layers = project?.layers;
  const workspace = project?.workspace;
  const profileId = profile?.id;
  const firmware = profile?.firmware_type;
  useEffect(() => {
    if (!enabled) {
      setStatus(null);
      return undefined;
    }
    let current = true;
    // The artwork moves while it is dragged: ask once it rests.
    const timer = window.setTimeout(() => {
      projectService.cylinderStatus()
        .then((next) => { if (current) setStatus(next); })
        .catch(() => { if (current) setStatus(null); });
    }, 150);
    return () => {
      current = false;
      window.clearTimeout(timer);
    };
  }, [enabled, diameter, axis, concave, mirror, fieldWidth, fieldHeight, objects, layers, workspace, profileId,
    firmware]);
  return enabled ? status : null;
}

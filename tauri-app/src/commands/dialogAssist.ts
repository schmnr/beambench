import {
  buildGrblExportDocument, calculateCalibratedStepsPerMm, computeStagedDiffs, parseGrblSettingsImport,
} from '../components/dialogs/grblSettingsMetadata';
import {
  buildRuidaExportDocument, calculateCalibratedRuidaStepLengthUm, computeRuidaStagedDiffs,
  formatRuidaNumericDisplay, parseRuidaSettingsImport,
} from '../components/dialogs/ruidaSettingsMetadata';
import { fitNinePoints } from '../services/bslAlignment';
import { mergeBslDraft } from '../services/bslDraft';
import { useProjectStore } from '../stores/projectStore';
import { useMachineStore } from '../stores/machineStore';
import { planArtworkRecovery } from '../utils/artworkBoundsRecovery';
import { pinSource } from '../utils/marking';
import { withMaterialEntries } from '../utils/materialPresets';
import { machineCapabilities } from '../utils/machineCapabilities';
import type { QualityTestPreviewResponse } from '../services/qualityTestService';
import type { RuidaSettingValue } from '../types/machine';
import i18n from '../i18n';

const tasks = {
  artwork_fit: 'object_id from the open project',
  grbl_import: 'text, settings from get_grbl_settings',
  grbl_export: 'settings from get_grbl_settings, optional profile_name',
  grbl_profile: 'settings from get_grbl_settings. Returns fields for a profile update',
  grbl_calibrate: 'current (steps/mm), requested and measured distances in mm',
  ruida_import: 'text, settings array from read_ruida_settings',
  ruida_export: 'settings array from read_ruida_settings, optional profile_name',
  ruida_calibrate: 'current (micrometres/step), requested and measured distances in mm',
  bsl_alignment: 'text with nine target X Y and measured X Y rows in mm, lens (offset_x_mm, offset_y_mm, rotation_deg, work_area_mm), center (x, y)',
  bsl_merge: 'report from import_galvo_config_file, optional draft from inspect_bsl_import',
  layer_preset: 'layer_id, optional name and material. Save the result with save_material_preset',
  cell_preset: 'preview with layers and cellLayerIds, zero-based index, optional name and material',
  recording: 'filename and base64 for a capture or hex log',
  events: 'text from an event CSV',
  correlate: 'trace with frames and markers, optional background frames',
  bundle: 'evidence, dossier, optional triage, network, include (idle and/or connect)',
  archive: 'files with filename, base64 and kind (pcap, settings or project)',
};

type Input = Record<string, unknown>;
function object(input: unknown): Input {
  if (!input || typeof input !== 'object' || Array.isArray(input)) throw new Error('Expected an input object.');
  return input as Input;
}
function requiredString(value: unknown) {
  if (typeof value !== 'string') throw new Error('Expected text.');
  return value;
}
function numeric(value: unknown) {
  if (typeof value !== 'number' || !Number.isFinite(value)) throw new Error('Expected a finite number.');
  return value;
}
function file(data: Input) {
  const bytes = Uint8Array.from(atob(requiredString(data.base64)), c => c.charCodeAt(0));
  return new File([bytes], requiredString(data.filename));
}

function material(input: Input, cell: boolean) {
  const { project } = useProjectStore.getState();
  const m = useMachineStore.getState();
  const profile = m.profiles.find(p => p.id === m.activeProfileId);
  const preview = input.preview as QualityTestPreviewResponse | undefined;
  const id = cell ? preview?.cellLayerIds?.[numeric(input.index)] : input.layer_id;
  const layer = (cell ? preview?.layers : project?.layers)?.find(l => l.id === id);
  if (!layer?.entries.length) throw new Error('No matching cell or layer.');
  const entries = (cell ? layer.entries.slice(0, 1) : layer.entries).map(e => pinSource(e, profile));
  const entry = entries[0];
  if (cell) {
    if (!profile) throw new Error('Select a machine for the test cell.');
    const features = machineCapabilities(profile);
    const source = features.source(entry.galvo);
    if (!source || !features.acceptsRecipe(entry.galvo) || !(entry.power_percent > 0 &&
      entry.power_percent <= Math.min(source.max_power_percent ?? 100, profile.max_power_percent ?? 100))) {
      throw new Error('Cell is incompatible with the active source.');
    }
  }
  return withMaterialEntries({
    id: crypto.randomUUID(), name: requiredString(input.name ?? layer.name),
    material: requiredString(input.material ?? ''), device_profile: profile?.name ?? '',
    thickness_mm: project?.material_height_mm ?? 0,
    operation: entry.operation, speed_mm_min: entry.speed_mm_min, power_percent: entry.power_percent,
    passes: entry.vector_settings?.passes ?? entry.raster_settings?.passes ?? 1,
    ...(!cell && { global_passes: layer.global_passes, focus_step_mm: layer.focus_step_mm }),
    notes: '', category: '',
  }, entries);
}

// Calculations only. Files are supplied inline, no local path reads, hardware calls,
// project writes or report submissions are reachable through this read-only operation.
export async function dialogAssist(task: string | undefined, value: unknown) {
  if (task === 'list') return tasks;
  const data = object(value);
  const name = data.profile_name == null ? null : requiredString(data.profile_name);
  switch (task) {
    case 'layer_preset': case 'cell_preset': return material(data, task === 'cell_preset');
    case 'artwork_fit': {
      const { project } = useProjectStore.getState();
      const plan = project && planArtworkRecovery(project, requiredString(data.object_id));
      if (!plan) throw new Error('No artwork recovery plan for this object.');
      const { rootId, bounds, target, scale, entries, grouped } = plan;
      return { rootId, bounds, target, scale, entries, grouped };
    }
    case 'grbl_calibrate': case 'ruida_calibrate': {
      const calculate = task === 'grbl_calibrate' ? calculateCalibratedStepsPerMm : calculateCalibratedRuidaStepLengthUm;
      return calculate(numeric(data.current), numeric(data.requested), numeric(data.measured));
    }
    case 'grbl_import': case 'grbl_export': case 'grbl_profile': {
      const settings = Object.fromEntries(Object.entries(object(data.settings)).map(([key, v]) => [key, requiredString(v)]));
      if (task === 'grbl_export') return buildGrblExportDocument(settings, name);
      if (task === 'grbl_profile') {
        const speed = Math.min(...[Number(settings.$110), Number(settings.$111)].filter(v => v > 0 && Number.isFinite(v)));
        const s = Number(settings.$30);
        return {
          ...(s > 0 && Number.isFinite(s) && { s_value_max: Math.round(s) }),
          ...(Number.isFinite(speed) && { max_speed_mm_min: Math.round(speed) }),
        };
      }
      const parsed = parseGrblSettingsImport(requiredString(data.text));
      if (!parsed.ok) return parsed;
      const changes = computeStagedDiffs(settings, parsed.settings);
      return { ...parsed, changes, values: changes.every(c => c.numericValue != null && c.oldValue !== '')
        ? changes.map(c => [c.id, c.numericValue]) : null };
    }
    case 'ruida_import': case 'ruida_export': {
      if (!Array.isArray(data.settings)) throw new Error('Supply the Ruida settings array.');
      const settings = data.settings as RuidaSettingValue[];
      if (task === 'ruida_export') return buildRuidaExportDocument(settings, name);
      const parsed = parseRuidaSettingsImport(requiredString(data.text), settings);
      if (!parsed.ok) return parsed;
      const staged: Record<number, string> = {};
      for (const setting of settings) {
        const raw = parsed.rawByAddress[setting.address];
        if (raw != null && raw !== setting.raw_value) {
          staged[setting.address] = setting.value_kind === 'number' ? formatRuidaNumericDisplay(setting, raw) : String(raw);
        }
      }
      return { ...parsed, changes: computeRuidaStagedDiffs(settings, staged) };
    }
    case 'bsl_alignment': {
      const lens = object(data.lens);
      const center = object(data.center);
      const fit = fitNinePoints(requiredString(data.text), {
        offset_x_mm: numeric(lens.offset_x_mm), offset_y_mm: numeric(lens.offset_y_mm),
        rotation_deg: numeric(lens.rotation_deg), work_area_mm: numeric(lens.work_area_mm),
      }, { x: numeric(center.x), y: numeric(center.y) });
      if (!fit) throw new Error('Invalid nine-point grid.');
      return fit;
    }
    case 'bsl_merge': return mergeBslDraft((data.draft ?? null) as Parameters<typeof mergeBslDraft>[0],
      data.report as Parameters<typeof mergeBslDraft>[1], file => i18n.t('dialog.galvo_config_import.cor_file_next_step', { file }));
    case 'recording': return (await import('../services/laserEvidenceFrames')).readRecording(file(data));
    case 'events': return (await import('../services/laserEvidence')).importEvents(requiredString(data.text));
    case 'correlate': {
      const { correlate } = await import('../services/laserEvidenceCorrelation');
      return correlate(object(data.trace), data.background as Parameters<typeof correlate>[1]);
    }
    case 'bundle': {
      const { driverBundle } = await import('../services/laserEvidenceFrames');
      type Args = Parameters<typeof driverBundle>;
      const include = data.include ?? [];
      if (!Array.isArray(include) || include.some(key => !['idle', 'connect'].includes(key))) throw new Error('Invalid recording selection.');
      return driverBundle(data.evidence as Args[0], data.dossier as Args[1], (data.triage ?? null) as Args[2], data.network === true, include);
    }
    case 'archive': {
      const { addFiles } = await import('../services/laserEvidenceArchive');
      let packed: Parameters<typeof addFiles>[0] = [];
      if (!Array.isArray(data.files)) throw new Error('Supply files.');
      for (const item of data.files) {
        const info = object(item);
        const kind = info.kind;
        if (kind !== 'pcap' && kind !== 'settings' && kind !== 'project') throw new Error('Invalid archive type.');
        packed = await addFiles(packed, [file(info)], kind);
      }
      return packed;
    }
    default: throw new Error('Unknown calculation. Use task "list".');
  }
}

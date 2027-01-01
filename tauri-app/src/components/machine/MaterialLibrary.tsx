import { MatchingMaterialButton } from './MatchingMaterialButton';
import { GalvoEntryControls } from '../properties/GalvoEntryControls';
import { ToolButton } from '../shared/ToolButton';
import { pinSource, khz, ns } from '../../utils/marking';
import { machineCapabilities } from '../../utils/machineCapabilities';
import { useMachineStore } from '../../stores/machineStore';
import { useSpeedTimeUnit } from '../../hooks/useSpeedTimeUnit';
import { useCallback, useEffect, useRef, useState, type InputHTMLAttributes } from 'react';
import type { TFunction } from 'i18next';
import { useTranslation } from 'react-i18next';
import { invoke } from '@tauri-apps/api/core';
import { save, open } from '@tauri-apps/plugin-dialog';

import { useMaterialStore } from '../../stores/materialStore.js';
import { useProjectStore } from '../../stores/projectStore.js';
import { useNotificationStore } from '../../stores/notificationStore.js';
import { wrapBackendError } from '../../i18n/errors';
import { useAppStore } from '../../stores/appStore.js';
import type { ClbImportReport, MaterialPreset } from '../../types/material.js';
import { MaterialLibraryImportReview } from './MaterialLibraryImportReview';
import type { OperationType } from '../../types/project.js';
import { newMaterialEntry, updateMaterialPrimary, withMaterialEntries } from '../../utils/materialPresets';
import {
  displaySpeedToMmMin,
  formatSpeedForDisplay,
  speedUnitLabel,
} from '../../utils/speedUnits.js';
import {
  mmToDisplay,
  displayToMm,
  roundDisplayLength,
  lengthUnitLabel,
  labelWithUnit,
} from '../../utils/lengthUnits';
import { usePanelHost } from '../../panels';
import { Download, Layers3, Upload, Check, ChevronDown, ChevronRight, CopyPlus, Pencil, Search, Trash2 } from '../../icons';
import { Button } from '../shared/Button';
import { IconButton } from '../shared/IconButton';
import { Field } from '../shared/Field';
import { Select, type SelectOption } from '../shared/Select';
import { EmptyState } from '../shared/EmptyState';
import { DIALOG_TONE, DialogNotice } from '../shared/DialogPrimitives';

/** The input well of a text field (as the art library search and the shared fields). */
const FIELD_CLASS =
  'h-bb-control rounded-bb-control bg-bb-input px-2 text-label text-bb-text shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))] placeholder:text-bb-text-muted';

type PlainInputProps = Omit<InputHTMLAttributes<HTMLInputElement>, 'type' | 'className'> & {
  className?: string;
  /** Drawn without its own well, inside a wrapper that has one (the search box). */
  bare?: boolean;
};

/**
 * The editor's text field. Each one sits inside `Field` (which names it) or has
 * its own aria-label. It keeps the editor's string drafts, so Save parses what
 * was typed exactly as before (an empty or odd value falls back the same way).
 */
function PlainInput({ className = '', bare = false, ...props }: PlainInputProps) {
  const inputClass = `${bare ? 'h-bb-control text-label text-bb-text placeholder:text-bb-text-muted' : FIELD_CLASS} ${className}`;
  return <input type="text" {...props} className={inputClass} />;
}

/** Which material groups the user has folded away, kept between sessions. */
const COLLAPSED_GROUPS_KEY = 'beam-bench.material-library.collapsed-groups';

function readCollapsedGroups(): Set<string> {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(COLLAPSED_GROUPS_KEY) ?? '[]');
    return new Set(Array.isArray(stored) ? stored.filter((name): name is string => typeof name === 'string') : []);
  } catch {
    return new Set();
  }
}

const OPERATION_OPTIONS: Array<{ value: OperationType; labelKey: string }> = [
  { value: 'line', labelKey: 'panels.machine.material_library.operation.line' },
  { value: 'fill', labelKey: 'panels.machine.material_library.operation.fill' },
  { value: 'offset_fill', labelKey: 'panels.machine.material_library.operation.offset_fill' },
  { value: 'image', labelKey: 'panels.machine.material_library.operation.image' },
];

const OPERATION_LABEL_KEYS: Record<OperationType, string> = {
  image: 'panels.machine.material_library.operation.image',
  fill: 'panels.machine.material_library.operation.fill',
  offset_fill: 'panels.machine.material_library.operation.offset_fill',
  cut: 'panels.machine.material_library.operation.cut',
  score: 'panels.machine.material_library.operation.score',
  tool: 'panels.machine.material_library.operation.tool',
  line: 'panels.machine.material_library.operation.line',
};

function operationLabel(operation: OperationType, t: (key: string) => string): string {
  return t(OPERATION_LABEL_KEYS[operation] ?? OPERATION_LABEL_KEYS.line);
}

function operationOptionsForEdit(
  operation: OperationType,
  t: TFunction,
): Array<{ value: OperationType; label: string }> {
  if (OPERATION_OPTIONS.some((option) => option.value === operation)) {
    return OPERATION_OPTIONS.map((option) => ({
      value: option.value,
      label: t(option.labelKey),
    }));
  }

  return [
    ...OPERATION_OPTIONS.map((option) => ({
      value: option.value,
      label: t(option.labelKey),
    })),
    {
      value: operation,
      label: t('panels.machine.material_library.operation_existing', {
        operation: operationLabel(operation, t),
      }),
    },
  ];
}

export function MaterialLibrary() {
  const { t } = useTranslation();
  const { orientation } = usePanelHost();
  const presets = useMaterialStore((s) => s.presets);
  const loadPresets = useMaterialStore((s) => s.loadPresets);
  const savePreset = useMaterialStore((s) => s.savePreset);
  const deletePreset = useMaterialStore((s) => s.deletePreset);
  const applyPreset = useMaterialStore((s) => s.applyPreset);
  const selectedLayerId = useProjectStore((s) => s.selectedLayerId);
  const project = useProjectStore((s) => s.project);
  const appSettings = useAppStore((s) => s.settings);
  const displayUnit = appSettings?.display_unit === 'inches' ? 'inches' : 'mm';
  const speedTimeUnit = useSpeedTimeUnit();
  const speedLabel = speedUnitLabel(displayUnit, speedTimeUnit);
  const formatThickness = (mm: number) => String(roundDisplayLength(mmToDisplay(mm, displayUnit), displayUnit));

  // Use explicit selection, or fall back to first layer (matches rest of app)
  const effectiveLayerId = selectedLayerId ?? project?.layers[0]?.id ?? null;

  const [search, setSearch] = useState('');
  const [importReview, setImportReview] = useState<ClbImportReport | null>(null);
  const [importBusy, setImportBusy] = useState(false);
  const [importError, setImportError] = useState<string | null>(null);
  const [opFilter, setOpFilter] = useState<string>('all');
  const [deviceFilter, setDeviceFilter] = useState<string>('all');
  const widthErrors = useRef(new Set<number>());
  const [editEntries, setEditEntries] = useState<MaterialPreset['entries']>();
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingPreset, setEditingPreset] = useState<MaterialPreset | null>(null);
  // The preset just added: its editor scrolls into view and takes focus once.
  const [revealId, setRevealId] = useState<string | null>(null);
  const [collapsedGroups, setCollapsedGroups] = useState(readCollapsedGroups);
  useEffect(() => {
    const refresh = () => { setCollapsedGroups(readCollapsedGroups()); };
    window.addEventListener('beambench:library-preferences', refresh);
    return () => window.removeEventListener('beambench:library-preferences', refresh);
  }, []);
  const storeCollapsedGroups = (next: Set<string>) => {
    setCollapsedGroups(next);
    try {
      localStorage.setItem(COLLAPSED_GROUPS_KEY, JSON.stringify([...next]));
      window.dispatchEvent(new Event('beambench:editor-choices'));
    } catch {
      // The choice simply does not outlive this session.
    }
  };
  const revealEditor = useCallback((element: HTMLDivElement | null) => {
    if (!element) return;
    element.scrollIntoView?.({ block: 'nearest' });
    const name = element.querySelector('input');
    name?.focus();
    name?.select();
    setRevealId(null);
  }, []);
  const [editName, setEditName] = useState('');
  const [editMaterial, setEditMaterial] = useState('');
  // Keep the original millimeters or the user's last input, never a rounded label.
  const [thicknessInput, setThicknessInput] = useState<{ text: string; unit: 'mm' | 'inches' } | null>(null);
  const thicknessMm = thicknessInput
    ? displayToMm(Number(thicknessInput.text), thicknessInput.unit)
    : editingPreset?.thickness_mm ?? 0;
  const editThickness = thicknessInput && (
    thicknessInput.unit === displayUnit || !thicknessInput.text.trim() || !Number.isFinite(thicknessMm)
  )
    ? thicknessInput.text
    : formatThickness(thicknessMm);
  const [editOperation, setEditOperation] = useState<OperationType>('line');
  const [speedInput, setSpeedInput] = useState<{
    text: string; unit: 'mm' | 'inches'; time: 'minutes' | 'seconds';
  } | null>(null);
  const speedMmMin = speedInput
    ? displaySpeedToMmMin(Number(speedInput.text), speedInput.unit, speedInput.time)
    : editingPreset?.speed_mm_min ?? 1000;
  const editSpeed = speedInput && (
    (speedInput.unit === displayUnit && speedInput.time === speedTimeUnit) ||
    !speedInput.text.trim() || !Number.isFinite(speedMmMin)
  )
    ? speedInput.text
    : formatSpeedForDisplay(speedMmMin, displayUnit, speedTimeUnit);
  const [editPower, setEditPower] = useState('50');
  const [editPasses, setEditPasses] = useState('1');
  const [editNotes, setEditNotes] = useState('');
  const [pendingEditPreset, setPendingEditPreset] = useState<MaterialPreset | null>(null);

  useEffect(() => {
    loadPresets();
  }, [loadPresets]);

  // Collect unique device profiles for filter dropdown
  const deviceProfiles = [...new Set((presets ?? []).map((p) => p.device_profile).filter(Boolean))] as string[];

  const filtered = (presets ?? []).filter(
    (p) =>
      (p.name.toLowerCase().includes(search.toLowerCase()) ||
      p.material.toLowerCase().includes(search.toLowerCase())) &&
      (opFilter === 'all' || (p.entries?.length ? p.entries.some((entry) => entry.operation === opFilter) : p.operation === opFilter)) &&
      (deviceFilter === 'all' || (p.device_profile ?? '') === deviceFilter || (!p.device_profile && deviceFilter === 'all')),
  );

  // Group by material, then sub-group by thickness
  const grouped = new Map<string, Map<string, MaterialPreset[]>>();
  for (const p of filtered) {
    const matKey = p.material || t('panels.machine.material_library.uncategorized');
    if (!grouped.has(matKey)) grouped.set(matKey, new Map());
    const thickKey = p.thickness_mm != null ? `${formatThickness(p.thickness_mm)}${lengthUnitLabel(displayUnit)}` : t('panels.machine.material_library.unspecified');
    const thickMap = grouped.get(matKey)!;
    const arr = thickMap.get(thickKey) ?? [];
    arr.push(p);
    thickMap.set(thickKey, arr);
  }

  // Groups in name order, so a material is where you expect it in a long list.
  const groups = [...grouped.entries()].sort(([a], [b]) =>
    a.localeCompare(b, undefined, { sensitivity: 'base', numeric: true }));
  // A search shows every match, and the preset being edited is never hidden.
  const isCollapsed = (material: string, thicknessMap: Map<string, MaterialPreset[]>) =>
    collapsedGroups.has(material) &&
    search === '' &&
    ![...thicknessMap.values()].some((list) => list.some((preset) => preset.id === editingId));
  const allCollapsed = groups.length > 0 && groups.every(([material]) => collapsedGroups.has(material));

  const profile = useMachineStore(s => s.profiles?.find(p => p.id === s.activeProfileId));
  const layerForRecipe = project?.layers.find(l => l.id === effectiveLayerId && !l.is_tool_layer);
  const features = machineCapabilities(profile);
  const canCapture = (entry: ReturnType<typeof newMaterialEntry>) =>
    !!features.source(entry.galvo) && features.acceptsRecipe(entry.galvo);
  const primary = layerForRecipe?.entries[0];
  const canAdd = !features.galvo || (primary && canCapture(primary));

  async function handleAdd(): Promise<void> {
    if (!canAdd) return;
    const seed = features.galvo && primary ? pinSource(primary, profile) : newMaterialEntry();
    const created = withMaterialEntries({
      id: crypto.randomUUID(),
      name: t('panels.machine.material_library.new_preset'),
      material: t('panels.machine.material_library.custom_material'),
      ...(features.galvo && { device_profile: profile?.name }),
      thickness_mm: features.galvo ? project?.material_height_mm ?? 0 : 3.0,
      operation: 'line',
      speed_mm_min: 1000,
      power_percent: 50,
      passes: 1,
      notes: '',
      category: '',
    }, [seed]);
    // Leave an edit in progress alone: its unsaved changes come first.
    const canOpen = editingId === null || !hasUnsavedChanges;
    if (!(await savePreset(created)) || !canOpen) return;
    // A new preset lands at the end of the list. Open it for editing and
    // bring it into view, so there is no hunting for it.
    setSearch('');
    setOpFilter('all');
    setDeviceFilter('all');
    beginEditing(created);
    setRevealId(created.id);
  }

  function handleDelete(preset: MaterialPreset): void {
    void Promise.resolve(deletePreset(preset.id)).then(() => {
      useNotificationStore.getState().push(
        t('panels.machine.material_library.deleted_notice', { name: preset.name }),
        'info',
        {
          actionLabel: t('menus.edit.undo'),
          onAction: () => { void savePreset(preset); },
          autoDismissMs: 12000,
        },
      );
    });
  }

  const hasUnsavedChanges = editingPreset !== null && (
      editEntries !== editingPreset.entries ||
      editName !== editingPreset.name ||
      editMaterial !== editingPreset.material ||
      thicknessMm !== editingPreset.thickness_mm ||
      editOperation !== editingPreset.operation ||
      speedMmMin !== editingPreset.speed_mm_min ||
      editPower !== String(editingPreset.power_percent) ||
      editPasses !== String(editingPreset.passes) ||
      editNotes !== (editingPreset.notes ?? '')
    );

  function beginEditing(preset: MaterialPreset): void {
    setPendingEditPreset(null);
    setEditingId(preset.id);
    setEditingPreset(preset);
    setEditEntries(preset.entries);
    widthErrors.current.clear();
    setEditName(preset.name);
    setEditMaterial(preset.material);
    setThicknessInput(null);
    setEditOperation(preset.operation);
    setSpeedInput(null);
    setEditPower(String(preset.power_percent));
    setEditPasses(String(preset.passes));
    setEditNotes(preset.notes ?? '');
  }

  function startEditing(preset: MaterialPreset): void {
    if (editingId !== null && editingId !== preset.id && hasUnsavedChanges) {
      setPendingEditPreset(preset);
      return;
    }

    beginEditing(preset);
  }

  async function handleSaveEdit() {
    if (editingId == null || editingPreset == null) return;
    if (widthErrors.current.size > 0 || (editEntries !== editingPreset.entries && (
      !profile || (editingPreset.device_profile && editingPreset.device_profile !== profile.name) ||
      editEntries?.some((entry, i) => entry !== editingPreset.entries?.[i] && !canCapture(entry))))) {
      useNotificationStore.getState().push(t('panels.machine.material_library.pulse_invalid'), 'warning');
      return;
    }
    const saved = await savePreset(updateMaterialPrimary({
      ...editingPreset,
      ...(editEntries && {entries: editEntries}),
      id: editingId,
      name: editName,
      material: editMaterial,
      thickness_mm: Number.isFinite(thicknessMm) && thicknessMm >= 0 ? thicknessMm : editingPreset.thickness_mm,
      operation: editOperation,
      speed_mm_min: Number.isFinite(speedMmMin) && speedMmMin > 0 ? speedMmMin : editingPreset.speed_mm_min,
      power_percent: editPower.trim() !== '' && Number.isFinite(Number(editPower)) && Number(editPower) >= 0 && Number(editPower) <= 100 ? Number(editPower) : editingPreset.power_percent,
      passes: Number(editPasses) || 1,
      notes: editNotes,
    }));
    if (saved) finishEditing();
  }

  function finishEditing(): void {
    setThicknessInput(null);
    setSpeedInput(null);
    setEditingId(null);
    setEditingPreset(null);
  }

  function handleDuplicate(preset: MaterialPreset): void {
    savePreset({
      ...preset,
      id: crypto.randomUUID(),
      name: t('panels.machine.material_library.copy_name', { name: preset.name }),
    });
  }

  async function handleExport() {
    try {
      const path = await save({
        filters: [{ name: 'JSON', extensions: ['json'] }],
        defaultPath: 'material-presets.json',
      });
      if (!path) return;
      await invoke('export_material_presets', { path });
      useNotificationStore.getState().push(t('panels.machine.material_library.presets_exported'), 'success');
    } catch (e) {
      useNotificationStore.getState().push(wrapBackendError(String(e)), 'error');
    }
  }

  async function handleImport() {
    setImportBusy(true);
    try {
      const selected = await open({
        filters: [{ name: 'JSON / CLB', extensions: ['json', 'clb'] }],
        multiple: false,
      });
      if (selected === null || Array.isArray(selected)) return;
      const path = selected;
      if (/\.clb$/i.test(path)) {
        const report = await invoke<ClbImportReport>('preview_clb_material_library', { path });
        setImportError(null);
        setImportReview(report);
        return;
      }
      await invoke<MaterialPreset[]>('import_material_presets', { path });
      await loadPresets();
      useNotificationStore.getState().push(t('panels.machine.material_library.presets_imported'), 'success');
    } catch (e) {
      useNotificationStore.getState().push(wrapBackendError(String(e)), 'error');
    } finally {
      setImportBusy(false);
    }
  }

  async function handleReviewedImport() {
    if (!importReview || importBusy) return;
    setImportBusy(true);
    setImportError(null);
    try {
      const merged = await invoke<MaterialPreset[]>('import_reviewed_material_presets', { presets: importReview.presets });
      // The response is the persisted library. Do not allow a failed follow-up
      // reload to offer a retry that would import the same presets twice.
      useMaterialStore.setState({ presets: merged });
      setImportReview(null);
      const added = merged.length - presets.length;
      const skipped = importReview.presets.length - added;
      useNotificationStore.getState().push(skipped > 0 && added >= 0
        ? t('panels.machine.material_library.import_count', { added, skipped })
        : t('panels.machine.material_library.presets_imported'), 'success');
    } catch (e) {
      setImportError(wrapBackendError(String(e)));
    } finally {
      setImportBusy(false);
    }
  }

  const operationFilterOptions: SelectOption[] = [
    { value: 'all', label: t('panels.machine.material_library.all_ops') },
    ...OPERATION_OPTIONS.map((opt) => ({ value: opt.value, label: t(opt.labelKey) })),
  ];
  const deviceFilterOptions: SelectOption[] = [
    { value: 'all', label: t('panels.machine.material_library.all_devices') },
    ...deviceProfiles.map((d) => ({ value: d, label: d })),
  ];
  const thicknessLabel = labelWithUnit(t('panels.machine.material_library.thickness_mm'), lengthUnitLabel(displayUnit));
  const speedFieldLabel = t('panels.machine.material_library.speed_with_unit', { unit: speedLabel });

  return (
    <div className={orientation === 'wide' ? 'bb-bottom-worklist' : 'flex flex-col gap-2 px-2 py-2 text-label text-bb-text'}>
      {importReview && <MaterialLibraryImportReview report={importReview} importing={importBusy} error={importError} onCancel={() => setImportReview(null)} onImport={() => void handleReviewedImport()} />}
      <div className="flex flex-col gap-2" data-worklist-tools>
      {pendingEditPreset && (
        <DialogNotice
          tone={DIALOG_TONE.warning}
          actions={(
            <>
              <Button tone="quiet" onClick={() => setPendingEditPreset(null)}>
                {t('dialog.machine_profile.keep_editing')}
              </Button>
              <Button
                onClick={() => {
                  const preset = pendingEditPreset;
                  if (preset) beginEditing(preset);
                }}
              >
                {t('dialog.machine_profile.discard')}
              </Button>
            </>
          )}
        >
          {t('panels.machine.material_library.discard_unsaved_changes')}
        </DialogNotice>
      )}
      <div className={`flex items-center gap-2 ${FIELD_CLASS}`}>
        <Search size={16} className="shrink-0 text-bb-text-muted" aria-hidden />
        <PlainInput
          aria-label={t('panels.machine.material_library.search_placeholder')}
          placeholder={t('panels.machine.material_library.search_placeholder')}
          className="min-w-0 flex-1 bg-transparent"
          bare
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <Select
          label={t('panels.machine.material_library.filter_operation')}
          hideLabel
          value={opFilter}
          options={operationFilterOptions}
          onChange={setOpFilter}
          testId="operation-filter"
        />
        {deviceProfiles.length > 0 && (
          <Select
            label={t('panels.machine.material_library.filter_device')}
            hideLabel
            value={deviceFilter}
            options={deviceFilterOptions}
            onChange={setDeviceFilter}
            testId="device-filter"
          />
        )}
      </div>
      <div className="flex flex-wrap items-center justify-center gap-1.5">
        <Button
          tone="primary"
          disabled={!canAdd}
          title={features.galvo ? t('marking.seed') : undefined}
          onClick={handleAdd}
        >
          {t('panels.machine.material_library.add')}
        </Button>
        <ToolButton label={t('panels.machine.material_library.import')} icon={<Upload size={16} aria-hidden />}
          data-testid="import-presets"
          disabled={importBusy || importReview !== null}
          onClick={() => void handleImport()} />
        <ToolButton label={t('panels.machine.material_library.export')} icon={<Download size={16} aria-hidden />}
          data-testid="export-presets"
          onClick={() => void handleExport()} />
        <ToolButton label={t('panels.machine.material_library.from_layer')} icon={<Layers3 size={16} aria-hidden />}
          data-testid="create-from-layer"
          disabled={!primary || (features.galvo && !layerForRecipe?.entries.every(canCapture))}
          onClick={() => {
            const layer = project?.layers.find((l) => l.id === effectiveLayerId);
            if (!layer || layer.is_tool_layer) return;
            const entry = layer.entries[0];
            if (!entry) return;
            savePreset(withMaterialEntries({
              id: crypto.randomUUID(),
              name: t('panels.machine.material_library.layer_preset_name', {
                layer: layer.name || t('panels.machine.material_library.layer'),
              }),
              material: t('panels.machine.material_library.custom_material'),
              ...(features.galvo && { device_profile: profile?.name }),
              thickness_mm: features.galvo ? project?.material_height_mm ?? 0 : 3.0,
              operation: entry.operation,
              speed_mm_min: entry.speed_mm_min,
              power_percent: entry.power_percent,
              passes: entry.vector_settings?.passes ?? entry.raster_settings?.passes ?? 1,
              ...((layer.global_passes ?? 1) > 1 && { global_passes: layer.global_passes }),
              ...((layer.focus_step_mm ?? 0) > 0 && { focus_step_mm: layer.focus_step_mm }),
              notes: '',
              category: '',
            }, layer.entries.map(e => pinSource(e, profile))));
          }} />
      </div>
      </div>

      <div className="flex flex-col gap-1" data-worklist-content>
      {grouped.size === 0 && (
        <EmptyState
          title={(presets ?? []).length === 0
            ? t('panels.machine.material_library.empty')
            : t('panels.art_library.no_matches')}
        />
      )}
      {groups.length > 1 && search === '' && (
        <div className="flex justify-end">
          <Button
            tone="quiet"
            data-testid="material-groups-toggle-all"
            onClick={() => storeCollapsedGroups(allCollapsed ? new Set() : new Set(groups.map(([material]) => material)))}
          >
            {allCollapsed
              ? t('panels.machine.material_library.expand_all')
              : t('panels.machine.material_library.collapse_all')}
          </Button>
        </div>
      )}
      {groups.map(([material, thicknessMap]) => {
        const collapsed = isCollapsed(material, thicknessMap);
        const count = [...thicknessMap.values()].reduce((total, list) => total + list.length, 0);
        return (
        <div key={material} data-testid="material-group" className="flex flex-col gap-0.5">
          <h4 className="m-0 flex min-w-0">
            <Button
              tone="quiet"
              fill
              className="min-w-0 !justify-start"
              aria-expanded={!collapsed}
              icon={collapsed ? <ChevronRight size={12} /> : <ChevronDown size={12} />}
              onClick={() => {
                const next = new Set(collapsedGroups);
                if (collapsed) next.delete(material); else next.add(material);
                storeCollapsedGroups(next);
              }}
            >
              <span className="min-w-0 truncate font-medium">{material}</span>
              <span className="shrink-0 tabular-nums text-bb-text-dim">{count}</span>
            </Button>
          </h4>
          {!collapsed && [...thicknessMap.entries()].map(([thickness, groupPresets]) => (
          <div key={thickness} data-testid="thickness-group" className="flex flex-col gap-0.5">
            {thicknessMap.size > 1 && (
              <div className="px-2 text-hint text-bb-text-dim">
                {thickness}
              </div>
            )}
          {profile && project && !editingId && <MatchingMaterialButton profile={profile} group={groupPresets}
            projectId={project.metadata.project_id} thickness={thickness} />}
          {groupPresets.map((preset) =>
            editingId === preset.id ? (
              <div
                key={preset.id}
                ref={preset.id === revealId ? revealEditor : undefined}
                data-testid="material-preset-editor"
                className="flex flex-col gap-1 rounded-bb-control bg-bb-surface-2 p-2 shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]"
              >
                {!!preset.entries?.length && <p className="m-0 text-hint text-bb-text-muted">{t(preset.entries.length > 1 ? 'panels.layer_settings.sub_layers_count' : 'panels.layer_settings.single_sub_layer', { count: preset.entries.length })}</p>}
                <Field label={t('panels.machine.material_library.name')}>
                  <PlainInput className="w-40" value={editName} onChange={(e) => setEditName(e.target.value)} />
                </Field>
                <Field label={t('panels.machine.material_library.material')}>
                  <PlainInput className="w-40" value={editMaterial} onChange={(e) => setEditMaterial(e.target.value)} />
                </Field>
                <Field label={thicknessLabel}>
                  <PlainInput className="w-24 text-right tabular-nums" inputMode="decimal" value={editThickness}
                    onChange={(e) => {
                      const text = e.target.value;
                      const original = formatThickness(editingPreset?.thickness_mm ?? preset.thickness_mm);
                      setThicknessInput(text === original ? null : { text, unit: displayUnit });
                    }} />
                </Field>
                <Select
                  label={t('dialog.material_test.operation')}
                  value={editOperation}
                  options={operationOptionsForEdit(editOperation, t)}
                  onChange={(value) => setEditOperation(value as OperationType)}
                  testId="operation-select"
                />
                <Field label={speedFieldLabel}>
                  <PlainInput className="w-24 text-right tabular-nums" inputMode="decimal" value={editSpeed}
                    onChange={(e) => {
                      const text = e.target.value;
                      const original = formatSpeedForDisplay(editingPreset?.speed_mm_min ?? preset.speed_mm_min, displayUnit, speedTimeUnit);
                      setSpeedInput(text === original ? null : { text, unit: displayUnit, time: speedTimeUnit });
                    }} />
                </Field>
                <Field label={t('panels.machine.material_library.power_percent')}>
                  <PlainInput className="w-24 text-right tabular-nums" inputMode="decimal" value={editPower} onChange={(e) => setEditPower(e.target.value)} />
                </Field>
                <Field label={t('panels.machine.material_library.passes')}>
                  <PlainInput className="w-24 text-right tabular-nums" inputMode="numeric" value={editPasses} onChange={(e) => setEditPasses(e.target.value)} />
                </Field>
                {features.galvo && profile?.galvo && (!preset.device_profile || preset.device_profile === profile.name) &&
                  editEntries?.map((entry, index) => {
                    const source = features.source(entry.galvo);
                    if (!source || entry.operation === 'tool') return null;
                    return <GalvoEntryControls key={index}
                      title={'#' + (index + 1) + ' · ' + operationLabel(entry.operation, t)}
                      profile={profile.galvo} bsl={features.bsl} fixedSource
                      settings={entry.galvo}
                      onWidthError={error => {
                        if (error) widthErrors.current.add(index);
                        else widthErrors.current.delete(index);
                      }}
                      onChange={settings => setEditEntries(entries => entries?.map((item,i) =>
                        i === index ? { ...item, galvo: {...settings, source_id: source.id} } : item))}
                    />;
                  })}
                <Field label={t('panels.machine.material_library.notes')}>
                  <PlainInput className="w-40" value={editNotes} onChange={(e) => setEditNotes(e.target.value)} />
                </Field>
                <div className="flex justify-end gap-2 pt-1">
                  <Button onClick={finishEditing}>
                    {t('common.cancel')}
                  </Button>
                  <Button tone="primary" onClick={() => void handleSaveEdit()}>
                    {t('common.save')}
                  </Button>
                </div>
              </div>
            ) : (
              <div
                key={preset.id}
                className="flex items-center gap-2 rounded-bb-control py-1 pl-2 pr-1 text-label text-bb-text-soft transition-colors hover:bg-bb-hover hover:text-bb-text"
              >
                <div className="min-w-0 flex-1">
                  <div className="truncate font-medium text-bb-text">{preset.name}</div>
                  {preset.entries?.map(({galvo}, index) => galvo && (
                    <div key={index} className="truncate text-hint text-bb-text-muted">
                      #{index + 1} {galvo.source_id}
                      {galvo.frequency_khz != null && <> · {khz(galvo.frequency_khz)}</>}
                      {galvo.pulse_width_ns != null && <> · {ns(galvo.pulse_width_ns)}</>}
                    </div>
                  ))}
                  {!!preset.entries?.length && <div className="truncate text-hint text-bb-text-muted">{t(preset.entries.length > 1 ? 'panels.layer_settings.sub_layers_count' : 'panels.layer_settings.single_sub_layer', { count: preset.entries.length })}</div>}
                  <div className="truncate text-hint text-bb-text-muted">
                    {preset.material}
                    {preset.thickness_mm != null ? ` - ${formatThickness(preset.thickness_mm)}${lengthUnitLabel(displayUnit)}` : ''}
                    {' | '}{operationLabel(preset.operation, t)} {formatSpeedForDisplay(preset.speed_mm_min, displayUnit, speedTimeUnit)} {speedLabel} {preset.power_percent}%
                  </div>
                </div>
                <div className="flex shrink-0 items-center" data-testid="material-row-actions">
                  <IconButton
                    size="header"
                    icon={<Check size={14} />}
                    label={t('common.apply')}
                    disabled={!effectiveLayerId}
                    onClick={() => applyPreset(preset.id, effectiveLayerId!)}
                  />
                  <IconButton
                    size="header"
                    icon={<CopyPlus size={14} />}
                    label={t('panels.machine.material_library.duplicate')}
                    onClick={() => handleDuplicate(preset)}
                  />
                  <IconButton
                    size="header"
                    icon={<Pencil size={14} />}
                    label={t('panels.machine.material_library.edit')}
                    onClick={() => startEditing(preset)}
                  />
                  <IconButton
                    size="header"
                    icon={<Trash2 size={14} />}
                    label={t('panels.machine.material_library.delete')}
                    onClick={() => handleDelete(preset)}
                  />
                </div>
              </div>
            ),
          )}
          </div>
          ))}
        </div>
        );
      })}
      </div>
    </div>
  );
}

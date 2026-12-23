import { useEffect, useId, useRef, useState } from 'react';
import type { FocusEvent, KeyboardEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { useMachineStore } from '../../stores/machineStore';
import { layerAirAssist } from '../../utils/airAssist';
import { getDocumentGeneration, useProjectStore } from '../../stores/projectStore';
import { projectService } from '../../services/projectService';
import { SubLayerModeControl, SubLayerStack } from '../properties/SubLayerStack';
import { CheckSquare, ChevronLeft, ChevronRight, Lock, ClipboardCopy, ClipboardPaste, Trash2 } from '../../icons';
import { useUiStore } from '../../stores/uiStore';
import { TextInput } from '../shared/TextInput';
import { RangeInput } from '../shared/RangeInput';
import { IconButton } from '../shared/IconButton';
import { ToggleSwitch } from '../shared/ToggleSwitch';
import { ColorDot } from '../shared/ColorDot';
import { EmptyState } from '../shared/EmptyState';
import { Tooltip } from '../shared/Tooltip';
import { PALETTE_COLORS, paletteColorLabelKey } from '../../constants/palette';
import { normColor, resolveDestinationLayer, reusableImageLayer } from '../../stores/layerFamilyResolver';
import { objectContentKind } from '../../commands/selectionContext';
import { selectionArtwork } from '../../utils/arrangementSelection';
import type { Layer, Project } from '../../types/project';
import { useNotificationStore } from '../../stores/notificationStore';
import {
  INSPECTOR_CARD_CLASS,
  INSPECTOR_HELP_TEXT_CLASS,
  INSPECTOR_SECTION_HEADER_CLASS,
  INSPECTOR_TITLE_BAR_CLASS,
} from '../shared/panelAppearance';
import { layerFillOpacity, layerUsesFilledAppearance } from '../../utils/layerAppearance';
import { displayLayerName } from './layerNaming';
import { usePanelHost } from '../../panels';

/** The layer colour is drawn as a swatch (ColorDot), never as a button fill. */
const SWATCH_SHAPE = 'swatch' as const;

function layerColorChoices(project: Project, active: Layer, objectIds: string[]) {
  const { layers } = project;
  if (objectIds.length === 0) {
    // With no selection this is a whole-layer recolor, so avoid collisions.
    const used = new Set(layers.map((layer) => normColor(layer.color_tag)));
    return PALETTE_COLORS.flatMap((color) => {
      const hex = normColor(color.hex);
      const current = hex === normColor(active.color_tag);
      if (!current && used.has(hex)) return [];
      return [{ color, current, existing: null, destination: null, mixed: false }];
    });
  }

  const selected = new Set(objectIds);
  const artwork = selectionArtwork(project, project.objects.filter((object) => selected.has(object.id)));
  const kinds = new Set(artwork.map((object) => objectContentKind(object.data, project.objects)));
  const layerIds = new Set(artwork.map((object) => object.layer_id));
  // Imported documents may use colors outside the standard palette.
  const colors = new Map(PALETTE_COLORS.map((color) => [normColor(color.hex), color]));
  for (const layer of layers) {
    const hex = normColor(layer.color_tag);
    if (hex && !colors.has(hex)) {
      colors.set(hex, { hex, name: '', is_tool_layer: layer.is_tool_layer });
    }
  }
  return [...colors.values()].map((color) => {
    const mixed = kinds.size > 1 && !color.is_tool_layer;
    const resolved = mixed ? null : resolveDestinationLayer({
      project,
      requestedLayerId: active.id,
      pendingColor: color.hex,
      contentKind: kinds.has('raster') ? 'raster' : 'non_raster',
    });
    const existing = resolved?.kind === 'resolved'
      ? layers.find((layer) => layer.id === resolved.layerId)
      : resolved && reusableImageLayer(project, resolved);
    const current = !!existing && layerIds.size === 1 && layerIds.has(existing.id);
    const destination = resolved?.kind === 'resolved' ? resolved.layerId : resolved;
    return { color, current, existing, destination, mixed };
  });
}

export function LayerList() {
  const { t } = useTranslation();
  const { orientation } = usePanelHost();
  const wide = orientation === 'wide';
  const project = useProjectStore((s) => s.project);
  const layers = project?.layers ?? [];
  const objects = project?.objects ?? [];
  const selectedObjectIds = useProjectStore((s) => s.selectedObjectIds);
  const reassignLayer = useProjectStore((s) => s.reassignLayer);
  const selectedLayerId = useProjectStore((s) => s.selectedLayerId);
  const updateLayer = useProjectStore((s) => s.updateLayer);
  const updateCutEntry = useProjectStore((s) => s.updateCutEntry);
  const reorderLayer = useProjectStore((s) => s.reorderLayer);
  const removeLayer = useProjectStore((s) => s.removeLayer);
  const selectObjects = useProjectStore((s) => s.selectObjects);
  const lockObjects = useProjectStore((s) => s.lockObjects);
  const unlockObjects = useProjectStore((s) => s.unlockObjects);
  const copyLayerSettings = useProjectStore((s) => s.copyLayerSettings);
  const pasteLayerSettings = useProjectStore((s) => s.pasteLayerSettings);
  const layerSettingsClipboard = useUiStore((s) => s.layerSettingsClipboard);
  const loadProject = useProjectStore((s) => s.loadProject);
  const [colorPicker, setColorPicker] = useState<{ left: number; top?: number; bottom?: number; maxHeight: number } | null>(null);
  const [layerNameDraft, setLayerNameDraft] = useState('');
  const [fillOpacityPercentDraft, setFillOpacityPercentDraft] = useState(100);
  const [activeCutEntryId, setActiveCutEntryId] = useState<string | null>(null);
  const colorSwatchRef = useRef<HTMLButtonElement>(null);
  const colorGridRef = useRef<HTMLDivElement>(null);
  const outputShowHelpId = useId();

  const selectedLayer = layers.find((l) => l.id === selectedLayerId) ?? null;
  const activeLayer = selectedLayer ?? layers[0] ?? null;
  const airAssist = useMachineStore(layerAirAssist);
  const singleCutEntry = activeLayer?.entries.length === 1 ? activeLayer.entries[0] : null;
  const activeLayerObjs = activeLayer ? objects.filter((o) => o.layer_id === activeLayer.id) : [];
  const layerAllLocked = activeLayerObjs.length > 0 && activeLayerObjs.every((o) => o.locked);
  const usesFilledAppearance = activeLayer ? layerUsesFilledAppearance(activeLayer) : false;
  const activeLayerDisplayName = activeLayer ? displayLayerName(activeLayer) : '';
  const activeLayerFillOpacityPercent = Math.round(activeLayer ? layerFillOpacity(activeLayer) * 100 : 100);
  const activeLayerEntryId = activeLayer?.entries.some((entry) => entry.id === activeCutEntryId)
    ? activeCutEntryId
    : activeLayer?.entries[0]?.id ?? null;

  useEffect(() => {
    setLayerNameDraft(activeLayerDisplayName);
  }, [activeLayer?.id, activeLayerDisplayName]);

  useEffect(() => {
    setFillOpacityPercentDraft(activeLayerFillOpacityPercent);
  }, [activeLayer?.id, activeLayerFillOpacityPercent]);

  const colorPickerOpen = colorPicker !== null;
  const moving = selectedObjectIds.length > 0;
  const colorLabel = t(moving ? 'menus.arrange.move_selected_objects' : 'panels.layers.quick_edit.color');
  // Opening the colour picker moves focus to the current colour (or the first one).
  useEffect(() => {
    if (!colorPickerOpen) return;
    const grid = colorGridRef.current;
    const target = grid?.querySelector<HTMLButtonElement>('button[aria-pressed="true"]')
      ?? grid?.querySelector<HTMLButtonElement>('button');
    target?.focus();
  }, [colorPickerOpen]);

  const closeColorPicker = () => {
    setColorPicker(null);
    colorSwatchRef.current?.focus();
  };

  /** Escape closes the picker at once (before a swatch tooltip can use it up). */
  const handleColorPickerKeyDownCapture = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    event.stopPropagation();
    closeColorPicker();
  };

  /**
   * Focus moving to something outside the picker (keyboard or assistive
   * technology) closes it and leaves focus where it went. Focus lost to nowhere
   * (the window losing focus, a click on the backdrop) is left to the backdrop.
   */
  const handleColorPickerBlur = (event: FocusEvent<HTMLDivElement>) => {
    const next = event.relatedTarget;
    if (next instanceof Node && !event.currentTarget.contains(next)) setColorPicker(null);
  };

  /** Arrow keys move between swatches in the six-column grid. */
  const handleColorPickerKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -6, ArrowDown: 6 }[event.key];
    if (step === undefined) return;
    const buttons = [...(colorGridRef.current?.querySelectorAll<HTMLButtonElement>('button') ?? [])];
    const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (index < 0) return;
    const next = buttons[index + step];
    event.preventDefault();
    event.stopPropagation();
    next?.focus();
  };

  const commitLayerName = async () => {
    // The input intentionally shows the friendly palette label for an
    // auto-named layer. Treat that displayed value as unchanged so focusing
    // and blurring does not replace the layer's stored name or add undo noise.
    if (!activeLayer || layerNameDraft === activeLayerDisplayName) return;
    const updated = await updateLayer(activeLayer.id, { name: layerNameDraft });
    if (!updated) {
      const currentLayer = useProjectStore.getState().project?.layers.find((layer) => layer.id === activeLayer.id);
      setLayerNameDraft(currentLayer ? displayLayerName(currentLayer) : displayLayerName(activeLayer));
    }
  };

  const commitFillOpacity = async (value: number) => {
    if (!activeLayer) return;
    const layerId = activeLayer.id;
    const updated = await updateLayer(layerId, { fill_opacity: value / 100 });
    if (!updated && useProjectStore.getState().selectedLayerId === layerId) {
      const currentLayer = useProjectStore.getState().project?.layers.find((layer) => layer.id === layerId);
      setFillOpacityPercentDraft(Math.round(currentLayer ? layerFillOpacity(currentLayer) * 100 : 100));
    }
  };

  const notifyLayerError = (messageKey: string, error: unknown) => {
    useNotificationStore.getState().push(t(messageKey, { detail: String(error) }), 'error');
  };

  const reloadLayers = async (invalidatePreview = false) => {
    try {
      await loadProject(invalidatePreview ? { invalidatePreview: true } : undefined);
    } catch (error) {
      notifyLayerError('panels.layers.errors.reload_layers', error);
    }
  };

  const handleToggleVisible = async (layerId: string, visible: boolean) => {
    try {
      await projectService.setLayerVisible(layerId, visible);
      await reloadLayers(true);
    } catch (error) {
      notifyLayerError('panels.layers.errors.update_visibility', error);
    }
  };
  const copyActiveLayerSettings = () => {
    if (!activeLayer || activeLayer.is_tool_layer) return;
    copyLayerSettings(activeLayer.id);
    useNotificationStore.getState().push(t('panels.layers.settings_copied'), 'success');
  };
  // M4: full-stack copy/paste via app-scoped clipboard. Backend mints fresh entry IDs and
  // replaces the target layer's entries[] in one atomic op (one undo snapshot).


  if (layers.length === 0) {
    return (
      <div className="m-2" data-testid="empty-layer-row">
        <EmptyState title={t('panels.layers.empty')} />
      </div>
    );
  }

  return (
    <div className={wide ? 'h-full min-h-0' : 'flex flex-col'}>
      {/* ── LAYER ─────────────────────────────────────────────── */}
      {activeLayer && (
        <div className={wide ? 'bb-wide-layer-card' : INSPECTOR_CARD_CLASS} data-testid="layer-block">
          <div className={INSPECTOR_TITLE_BAR_CLASS} data-testid="layer-title-bar">
            <span className="text-title text-bb-text">
              {t('panels.properties.layer')}
            </span>
            <div className="ml-auto flex shrink-0 items-center gap-px" data-testid="layer-header-actions">
              <IconButton
                size="header"
                testId="select-all-on-layer"
                icon={<CheckSquare size={16} />}
                label={t('panels.layers.select_all_objects_title')}
                disabled={!objects.some((o) => o.layer_id === activeLayer.id)}
                onClick={() => {
                  const layerObjIds = objects
                    .filter((o) => o.layer_id === activeLayer.id)
                    .map((o) => o.id)
                    .reverse();
                  selectObjects(layerObjIds);
                }}
              />
              <IconButton
                size="header"
                testId="lock-layer"
                icon={<Lock size={16} />}
                label={t('panels.layers.toggle_lock_title')}
                pressed={layerAllLocked}
                disabled={!objects.some((o) => o.layer_id === activeLayer.id)}
                onClick={() => {
                  const layerObjs = objects.filter((o) => o.layer_id === activeLayer.id);
                  const layerObjectIds = layerObjs.map((o) => o.id);
                  if (layerObjectIds.length === 0) return;
                  if (layerAllLocked) void unlockObjects(layerObjectIds);
                  else void lockObjects(layerObjectIds);
                }}
              />
              <IconButton
                size="header"
                testId="copy-layer-settings"
                icon={<ClipboardCopy size={16} />}
                label={t('panels.layers.copy_settings_title')}
                onClick={copyActiveLayerSettings}
                disabled={activeLayer.is_tool_layer}
              />
              <IconButton
                size="header"
                testId="paste-layer-settings"
                icon={<ClipboardPaste size={16} />}
                label={
                  layerSettingsClipboard && layerSettingsClipboard.length > 0
                    ? t('panels.layers.paste_settings_title')
                    : t('panels.layers.no_layer_settings_on_clipboard')
                }
                disabled={activeLayer.is_tool_layer || !layerSettingsClipboard || layerSettingsClipboard.length === 0}
                onClick={() => void pasteLayerSettings(activeLayer.id)}
              />
              <span aria-hidden="true" className="mx-0.5 h-4 w-px bg-bb-border" />
              {/* Move the layer earlier/later in the run order (tab order) */}
              <IconButton
                size="header"
                testId="layer-move-earlier"
                icon={<ChevronLeft size={16} weight="bold" />}
                label={t('panels.layers.move_up')}
                disabled={layers.findIndex((l) => l.id === activeLayer.id) === 0}
                onClick={() => void reorderLayer(activeLayer.id, layers.findIndex((l) => l.id === activeLayer.id) - 1)}
              />
              <IconButton
                size="header"
                testId="layer-move-later"
                icon={<ChevronRight size={16} weight="bold" />}
                label={t('panels.layers.move_down')}
                disabled={layers.findIndex((l) => l.id === activeLayer.id) === layers.length - 1}
                onClick={() => void reorderLayer(activeLayer.id, layers.findIndex((l) => l.id === activeLayer.id) + 1)}
              />
              <IconButton
                size="header"
                testId="delete-layer"
                icon={<Trash2 size={16} />}
                label={t('panels.layers.delete_layer')}
                onClick={() => void removeLayer(activeLayer.id)}
              />
            </div>
          </div>

          <div className="px-3 py-2.5" data-layer-summary>
          <div className="flex items-center gap-2" data-testid="quick-edit">
            <div className="min-w-0 flex-1 [&_input]:min-w-0 [&_input]:w-full">
              <TextInput
                label={t('panels.properties.name')}
                value={layerNameDraft}
                onChange={setLayerNameDraft}
                onBlur={() => void commitLayerName()}
                onKeyDown={(event) => {
                  if (event.key === 'Enter') event.currentTarget.blur();
                }}
                data-testid="layer-quick-name-input"
              />
            </div>
              <Tooltip label={colorLabel}>
                <button data-testid="quick-edit-color"
                  ref={colorSwatchRef}
                  type="button"
                  className="flex shrink-0 rounded-bb-control p-0 hover:ring-1 hover:ring-bb-accent"
                  onClick={(e) => {
                    const rect = e.currentTarget.getBoundingClientRect();
                    const below = window.innerHeight - rect.bottom - 12;
                    const above = rect.top - 12;
                    const openDown = below >= 264 || below >= above;
                    const maxHeight = Math.min(264, openDown ? below : above);
                    setColorPicker((cur) => (cur ? null : {
                      left: Math.max(8, Math.min(rect.right - 232, window.innerWidth - 240)),
                      ...(openDown ? { top: rect.bottom + 4 } : { bottom: window.innerHeight - rect.top + 4 }),
                      maxHeight,
                    }));
                  }}
                  aria-label={colorLabel}
                  aria-haspopup="dialog"
                  aria-expanded={colorPickerOpen}
                >
                  <ColorDot color={activeLayer.color_tag} size={28} shape={SWATCH_SHAPE} />
                </button>
              </Tooltip>
          </div>

          <div className={`mt-1 ${INSPECTOR_HELP_TEXT_CLASS}`} data-testid="layer-settings-scope">
            {t('panels.layers.settings_scope', { count: activeLayerObjs.length })}
          </div>

            <div className="mt-2 flex flex-wrap items-center gap-x-5 gap-y-2" data-testid="layer-quick-controls">
              <label className="flex cursor-pointer items-center gap-[7px] whitespace-nowrap text-label text-bb-text-soft">
                <ToggleSwitch
                  role="switch"
                  active={activeLayer.visible !== false}
                  aria-label={t('panels.layers.header.show')}
                  describedBy={outputShowHelpId}
                  onClick={() => void handleToggleVisible(activeLayer.id, activeLayer.visible === false)}
                  testId="show-toggle"
                />
                {t('panels.layers.header.show')}
              </label>
              {!activeLayer.is_tool_layer && (
                <label className="flex cursor-pointer items-center gap-[7px] whitespace-nowrap text-label text-bb-text-soft">
                  <ToggleSwitch
                    role="switch"
                    active={activeLayer.enabled}
                    aria-label={t('panels.layers.header.output')}
                    describedBy={outputShowHelpId}
                    onClick={() => void updateLayer(activeLayer.id, { enabled: !activeLayer.enabled })}
                    testId="output-toggle"
                  />
                  {t('panels.layers.header.output')}
                </label>
              )}
              {!activeLayer.is_tool_layer && singleCutEntry && airAssist === 'toggle' && (
                <label className="flex cursor-pointer items-center gap-[7px] whitespace-nowrap text-label text-bb-text-soft">
                  <ToggleSwitch
                    role="switch"
                    active={singleCutEntry.air_assist}
                    aria-label={t('panels.sub_layer_stack.air_assist')}
                    onClick={() => void updateCutEntry(activeLayer.id, singleCutEntry.id, { air_assist: !singleCutEntry.air_assist })}
                    testId={`sub-layer-air-assist-${singleCutEntry.id}`}
                  />
                  {t('panels.sub_layer_stack.air_assist')}
                </label>
              )}
            </div>

          {wide && !activeLayer.is_tool_layer && (
            <SubLayerModeControl
              layerId={activeLayer.id}
              entryId={activeLayerEntryId}
              className="mt-2.5"
            />
          )}

          <div id={outputShowHelpId} className={`mt-1.5 ${INSPECTOR_HELP_TEXT_CLASS}`} data-layer-helper data-testid="layer-output-show-help">
            {activeLayer.is_tool_layer
              ? t('panels.layers.tool_layer_help', {
                defaultValue: 'Tool layers are guides and never produce laser output.',
              })
              : t('panels.layers.output_show_help', {
                defaultValue: 'Output includes this layer in the laser job. Show changes only the canvas view.',
              })}
          </div>

          {usesFilledAppearance && (
            <div className="mt-3" data-testid="layer-fill-opacity-control">
              <RangeInput
                label={`${t('panels.machine.camera.opacity')} (%)`}
                value={fillOpacityPercentDraft}
                min={0}
                max={100}
                step={1}
                onChange={setFillOpacityPercentDraft}
                onCommit={(value) => void commitFillOpacity(value)}
                testId="layer-fill-opacity"
              />
              <div className={`mt-1 ${INSPECTOR_HELP_TEXT_CLASS}`} data-layer-helper>
                {t('panels.layers.opacity_help', {
                  defaultValue: 'Canvas preview only. This does not change laser power or image processing.',
                })}
              </div>
            </div>
          )}

          </div>

          {/* Cut settings — flat for a single sub-layer; the stacked
              sub-layer UI only appears once a second one exists. */}
          {!activeLayer.is_tool_layer && (
            <div className="border-t border-bb-border px-3 py-2.5" data-layer-process>
              {activeLayer.entries.length > 1 && (
                <div className={`${INSPECTOR_SECTION_HEADER_CLASS} pb-2`}>
                  {t('panels.sub_layer_stack.title')}
                </div>
              )}
              <SubLayerStack
                // A newly opened document drops unsaved cut-setting drafts, even with identical IDs and values.
                key={getDocumentGeneration()}
                layerId={activeLayer.id}
                activeEntryId={wide ? activeLayerEntryId : undefined}
                onActiveEntryChange={wide ? setActiveCutEntryId : undefined}
                showAirAssist={!singleCutEntry}
              />
            </div>
          )}
        </div>
      )}

      {/* Layer color picker: fixed position so nothing clips it */}
      {colorPicker && activeLayer && project && (
        <>
          <div className="fixed inset-0 z-40" data-testid="layer-color-picker-backdrop" onClick={closeColorPicker} />
          <div
            role="dialog"
            aria-label={colorLabel}
            className="fixed z-50 w-[232px] overflow-y-auto rounded-bb-panel bg-bb-surface-elevated p-3 shadow-bb-popover"
            style={colorPicker}
            data-testid="layer-color-picker"
            onKeyDownCapture={handleColorPickerKeyDownCapture}
            onKeyDown={handleColorPickerKeyDown}
            onBlur={handleColorPickerBlur}
          >
            {moving && <div className="mb-2 text-label font-medium text-bb-text">{colorLabel}</div>}
            <div ref={colorGridRef} className="grid grid-cols-6 gap-2">
              {layerColorChoices(project, activeLayer, selectedObjectIds).map(({ color: c, current, existing, destination, mixed }) => {
                const name = c.name ? t(paletteColorLabelKey(c), { defaultValue: c.hex }) : c.hex;
                const detail = mixed ? t('errors.move_images_separately')
                  : existing ? displayLayerName(existing) : moving ? t('panels.layers.add_layer') : '';
                return (
                  <Tooltip key={c.hex} label={detail ? `${name} · ${detail}` : name}>
                    <button type="button"
                      aria-label={name}
                      aria-description={detail || undefined}
                      aria-disabled={mixed || undefined}
                      aria-pressed={current}
                      className={`relative flex h-7 w-7 items-center justify-center rounded-bb-control p-0 hover:ring-2 hover:ring-bb-accent aria-disabled:opacity-40 ${
                        current
                          ? 'ring-2 ring-bb-accent'
                          : c.is_tool_layer
                            ? 'border border-dashed border-bb-text-muted'
                            : ''
                      }`}
                      onClick={() => {
                        if (mixed) return;
                        closeColorPicker();
                        if (current) return;
                        if (destination) {
                          void reassignLayer(selectedObjectIds, destination);
                        } else if (!moving) {
                          void updateLayer(activeLayer.id, { color_tag: c.hex });
                        }
                      }}
                    >
                      <ColorDot color={c.hex} size={c.is_tool_layer && !current ? 24 : 28} shape={SWATCH_SHAPE} />
                      {existing && (
                        <span aria-hidden className="absolute bottom-1 right-1 h-1.5 w-1.5 rounded-full bg-bb-text ring-1 ring-bb-bg" />
                      )}
                    </button>
                  </Tooltip>
                );
              })}
            </div>
          </div>
        </>
      )}
    </div>
  );
}

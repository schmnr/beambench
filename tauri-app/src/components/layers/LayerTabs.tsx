import { useMachineStore } from '../../stores/machineStore';
import { machineCapabilities } from '../../utils/machineCapabilities';
import { sourceDisplayName, sourceLabels } from '../../canvas/previewSources';
import { useSpeedTimeUnit } from '../../hooks/useSpeedTimeUnit';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Eye, EyeOff, Plus } from '../../icons';
import { colorDefault, setColorDefault } from '../../utils/colorDefaults';
import { useProjectStore } from '../../stores/projectStore';
import { useAppStore } from '../../stores/appStore';
import { projectService } from '../../services/projectService';
import { useNotificationStore } from '../../stores/notificationStore';
import { wrapBackendError } from '../../i18n/errors';
import { resolveDestinationLayer, normColor } from '../../stores/layerFamilyResolver';
import { PALETTE_COLORS } from '../../constants/palette';
import { formatSpeedForDisplay, speedUnitLabel } from '../../utils/speedUnits';
import { useUiStore } from '../../stores/uiStore';
import { ContextMenu } from '../shared/ContextMenu';
import { IconButton } from '../shared/IconButton';
import { Tooltip } from '../shared/Tooltip';
import { buildLayerContextMenuItems } from './layerMenuItems';
import { buildLayerListHeaderMenuItems } from './LayerListHeaderMenu';
import { CutSettingsEditor } from './CutSettingsEditor';
import { displayLayerName, layerOperation, operationDisplayLabel } from './layerNaming';
import { LayerModeIcon } from './LayerModeIcon';

const ONLY_THIS_ON = 'only_this_on' as const;
const DESIGN_WORKSPACE = 'design' as const;
const LAYERS_PANEL_ID = 'cuts_layers';

/**
 * Layer tabs above the workspace. One tab per layer: color dot, name,
 * speed/power summary, visibility eye. Clicking a tab sets the active layer
 * for new objects. Moving existing objects between layers is an explicit
 * action elsewhere in the UI. The `+` tab creates a layer using the first
 * unused palette color.
 */
function notifySettingsError(error: unknown) {
  useNotificationStore.getState().push(wrapBackendError(String(error)), 'error');
}

export function LayerTabs() {
  const { t } = useTranslation();
  const project = useProjectStore((s) => s.project);
  const selectedLayerId = useProjectStore((s) => s.selectedLayerId);
  const selectLayer = useProjectStore((s) => s.selectLayer);
  const addLayer = useProjectStore((s) => s.addLayer);
  const updateLayer = useProjectStore((s) => s.updateLayer);
  const loadProject = useProjectStore((s) => s.loadProject);
  const reorderLayer = useProjectStore((s) => s.reorderLayer);
  const removeLayer = useProjectStore((s) => s.removeLayer);
  const lockObjects = useProjectStore((s) => s.lockObjects);
  const unlockObjects = useProjectStore((s) => s.unlockObjects);
  const selectObjects = useProjectStore((s) => s.selectObjects);
  const selectedObjectIds = useProjectStore((s) => s.selectedObjectIds);
  const reassignLayer = useProjectStore((s) => s.reassignLayer);
  const copyLayerSettings = useProjectStore((s) => s.copyLayerSettings);
  const pasteLayerSettings = useProjectStore((s) => s.pasteLayerSettings);
  const setAllLayersEnabled = useProjectStore((s) => s.setAllLayersEnabled);
  const setAllLayersVisible = useProjectStore((s) => s.setAllLayersVisible);
  const sortLayersCutLast = useProjectStore((s) => s.sortLayersCutLast);
  const flashLayer = useUiStore((s) => s.flashLayer);
  const workspaceMode = useUiStore((s) => s.workspaceMode);
  const layerSettingsClipboard = useUiStore((s) => s.layerSettingsClipboard);
  const displayUnit = useAppStore((s) => s.settings?.display_unit) === 'inches' ? 'inches' : 'mm';
  const speedTimeUnit = useSpeedTimeUnit();
  const profile = useMachineStore(s => s.profiles?.find(p => p.id === s.activeProfileId));
  const features = machineCapabilities(profile);
  const [dragIndex, setDragIndex] = useState<number | null>(null);
  const [dropIndex, setDropIndex] = useState<number | null>(null);
  const [contextMenu, setContextMenu] = useState<{ x: number; y: number; layerId: string } | null>(null);
  const [stripMenu, setStripMenu] = useState<{ x: number; y: number } | null>(null);
  // While the pointer is on a tab's mode icon, that tab's hint names the mode.
  const [modeHintLayerId, setModeHintLayerId] = useState<string | null>(null);
  const [editingLayerId, setEditingLayerId] = useState<string | null>(null);
  const [renamingLayerId, setRenamingLayerId] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState('');

  if (!project) return null;

  const revealLayersPanel = () => {
    const ui = useUiStore.getState();
    if (ui.workspaceMode !== DESIGN_WORKSPACE) return;
    if (!ui.sidePanelsVisible) ui.toggleSidePanels();
    useUiStore.getState().showPanel(LAYERS_PANEL_ID);
  };

  const handleTabClick = (layerId: string, shiftKey: boolean) => {
    if (shiftKey) {
      // Shift-click selects all objects on the layer (old row behavior).
      const layerObjIds = project.objects
        .filter((o) => o.layer_id === layerId)
        .map((o) => o.id)
        .reverse();
      selectObjects(layerObjIds);
      return;
    }
    selectLayer(layerId);
    revealLayersPanel();
  };

  const handleCommitRename = async () => {
    if (renamingLayerId && renameValue.trim()) {
      const renamed = await updateLayer(renamingLayerId, { name: renameValue.trim() });
      if (!renamed) return;
    }
    setRenamingLayerId(null);
  };

  const handleToggleVisible = async (layerId: string, visible: boolean) => {
    try {
      await projectService.setLayerVisible(layerId, visible);
      await loadProject({ invalidatePreview: true });
    } catch (error) {
      useNotificationStore.getState().push(wrapBackendError(String(error)), 'error');
    }
  };

  const createOrSelectLayerForColor = async (colorHex: string) => {
    const out = resolveDestinationLayer({
      project,
      requestedLayerId: null,
      pendingColor: colorHex,
      selectedLayerId: null,
      contentKind: 'non_raster',
    });
    if (out.kind === 'needs_create') {
      const existing = new Set(project.layers.map(l => l.id));
      await addLayer(out.suggestedName, out.operation);
      const current = useProjectStore.getState().project;
      if (!current || current.metadata.project_id !== project.metadata.project_id) return;
      const added = current.layers.filter(l => !existing.has(l.id));
      if (added.length !== 1) return;
      const created = added[0];
      if (!await updateLayer(created.id, { color_tag: out.colorTag })) return;
      const entry = created.entries[0];
      const saved = entry && colorDefault(current.machine_profile_id, out.colorTag, entry.operation);
      const latest = useProjectStore.getState().project;
      if (saved && latest && latest.metadata.project_id === current.metadata.project_id
          && current.machine_profile_id === latest.machine_profile_id
          && current.machine_profile_id === useMachineStore.getState().activeProfileId
          && latest.layers.some(layer => layer.id === created.id && layer.entries[0]?.id === entry.id && layer.color_tag === out.colorTag)) {
        await useProjectStore.getState().updateCutEntry(created.id, entry.id, saved);
      }
    } else {
      selectLayer(out.layerId);
    }
  };

  const handleAddLayer = async () => {
    if (useUiStore.getState().workspaceMode === 'run') return;
    revealLayersPanel();
    const used = new Set(project.layers.map((l) => normColor(l.color_tag)));
    const nextColor = PALETTE_COLORS.find(
      (c) => !c.is_tool_layer && !used.has(normColor(c.hex)),
    );
    if (!nextColor) return;
    await createOrSelectLayerForColor(nextColor.hex);
  };


  return (
    <div
      className="no-select flex items-center gap-0.5 overflow-x-auto scrollbar-none px-2 py-1.5 bg-bb-bg"
      role="tablist"
      onContextMenu={(e) => {
        // Right-click on the strip background: batch enable/show/sort menu.
        if (e.target === e.currentTarget) {
          e.preventDefault();
          setStripMenu({ x: e.clientX, y: e.clientY });
        }
      }}
    >
      {project.layers.map((layer, index) => {
        const activeLayerId = selectedLayerId ?? project.layers[0]?.id;
        const active = layer.id === activeLayerId;
        const entry = layer.entries[0];
        const operation = layerOperation(layer);
        const sources = profile?.galvo && !layer.is_tool_layer
          ? [...new Set(layer.entries.filter(e => e.output_enabled !== false).map(e => {
            const source = features.source(e.galvo);
            return source ? sourceDisplayName(source, t) || t(sourceLabels[source.kind]) : t('dialog.preview.source_unknown');
          }))].join(' / ') : '';
        const hidden = layer.visible === false;
        const showEye = active || hidden;
        const name = displayLayerName(layer);
        return (
          // The tab and its eye share one row; the eye is not nested in the tab button.
          <div
            key={layer.id}
            role="presentation"
            className={`relative flex items-center ${active ? 'flex-shrink-0' : 'min-w-0 flex-shrink'}`}
            // Inactive tabs compress browser-style; active keeps full detail.
            style={active ? undefined : { maxWidth: '8rem', minWidth: '1.9rem' }}
          >
          <Tooltip
            label={modeHintLayerId === layer.id
              ? operationDisplayLabel(operation)
              : [layer.name, sources].filter(Boolean).join(' · ')}
          >
          <button onClick={(e) => handleTabClick(layer.id, e.shiftKey)}
            type="button"
            onDoubleClick={() => {
              if (workspaceMode === 'run') return;
              if (!layer.is_tool_layer) setEditingLayerId(layer.id);
            }}
            onContextMenu={(e) => {
              if (workspaceMode === 'run') return;
              e.preventDefault();
              e.stopPropagation();
              selectLayer(layer.id);
              if (e.shiftKey) {
                // Shift-right-click: flash the layer's content instead of a menu.
                flashLayer(layer.id);
                return;
              }
              queueMicrotask(() => setContextMenu({ x: e.clientX, y: e.clientY, layerId: layer.id }));
            }}
            draggable={workspaceMode === 'design'}
            role="tab"
            aria-selected={active}
            data-testid="layer-tab"
            onDragStart={(e) => {
              if (workspaceMode === 'run') return;
              setDragIndex(index);
              e.dataTransfer.effectAllowed = 'move';
            }}
            onDragOver={(e) => {
              if (dragIndex === null || dragIndex === index) return;
              e.preventDefault();
              e.dataTransfer.dropEffect = 'move';
              setDropIndex(index);
            }}
            onDragLeave={() => {
              if (dropIndex === index) setDropIndex(null);
            }}
            onDrop={(e) => {
              e.preventDefault();
              if (dragIndex !== null && dragIndex !== index) {
                const dragged = project.layers[dragIndex];
                // reorderLayer takes the final position, so the tab lands on the hovered slot.
                if (dragged) void reorderLayer(dragged.id, index);
              }
              setDragIndex(null);
              setDropIndex(null);
            }}
            onDragEnd={() => {
              setDragIndex(null);
              setDropIndex(null);
            }}
            className={`relative flex h-[26px] min-w-0 flex-1 items-center gap-1.5 rounded-[6px] border pl-2.5 ${showEye ? 'pr-6' : 'pr-2.5'} text-label transition-colors ${
              active
                ? 'border-bb-button-border bg-bb-surface-2 font-semibold text-bb-text'
                : `font-medium text-bb-text-muted hover:bg-bb-hover hover:text-bb-text ${
                  layer.is_tool_layer ? 'border-bb-button-border' : 'border-transparent'
                }`
            } ${layer.is_tool_layer ? 'border-dashed' : ''} ${dragIndex === index ? 'opacity-40' : ''}`}
            style={dropIndex === index
              ? { outline: '2px solid rgb(var(--bb-accent))', outlineOffset: -2 }
              : undefined}
          >
            <span
              className="h-2 w-2 flex-shrink-0 rounded-full"
              style={{ backgroundColor: layer.color_tag }}
            />
            <span
              className="flex shrink-0 items-center"
              role="img"
              aria-label={`${t('panels.layers.header.mode')}: ${operationDisplayLabel(operation)}`}
              onMouseEnter={() => setModeHintLayerId(layer.id)}
              onMouseLeave={() => setModeHintLayerId(null)}
            >
              <LayerModeIcon operation={operation} size={11} testId="tab-mode-icon" />
            </span>
            {renamingLayerId === layer.id ? (
              <input aria-label={t('panels.properties.name')}
                autoFocus
                className="h-5 w-24 rounded-[4px] border border-bb-accent bg-bb-input px-1 text-hint text-bb-text"
                value={renameValue}
                onChange={(e) => setRenameValue(e.target.value)}
                onBlur={() => { void handleCommitRename(); }}
                onKeyDown={(e) => {
                  e.stopPropagation();
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    e.currentTarget.blur();
                  }
                  if (e.key === 'Escape') {
                    e.preventDefault();
                    setRenamingLayerId(null);
                  }
                }}
                onClick={(e) => e.stopPropagation()}
                data-testid="tab-rename-input"
              />
            ) : (
              <span className="min-w-0 max-w-32 truncate" data-testid="tab-label">{name}</span>
            )}
            {active && sources && <span className="max-w-32 truncate">{sources}</span>}
            {active && !layer.is_tool_layer && entry && (
              <span className="flex-shrink-0 font-normal text-bb-text-muted" data-testid="speed-power">
                {formatSpeedForDisplay(entry.speed_mm_min ?? 1000, displayUnit, speedTimeUnit)}/{entry.power_percent ?? 50}%
              </span>
            )}
          </button>
          </Tooltip>
          {showEye && (
            <button type="button"
              aria-label={t(hidden ? 'panels.outliner.show_named' : 'panels.outliner.hide_named', { name })}
              // While a tab is dragged the eye lets the drag reach the tab under it.
              className={`absolute right-1 flex h-5 w-5 items-center justify-center rounded-[4px] transition-colors hover:bg-bb-hover hover:text-bb-text ${
                hidden ? 'text-bb-text-dim opacity-60' : 'text-bb-text-muted'
              } ${dragIndex !== null ? 'pointer-events-none' : ''}`}
              onClick={() => void handleToggleVisible(layer.id, hidden)}
              onKeyDown={(e) => {
                // Keep Enter and Space away from the window's shortcuts; the button still clicks.
                if (e.key === 'Enter' || e.key === ' ') e.stopPropagation();
              }}
            >
              {hidden ? <EyeOff size={12} /> : <Eye size={12} />}
            </button>
          )}
          </div>
        );
      })}
      {workspaceMode === 'design' && (
        <div className="flex flex-shrink-0 items-center">
          <IconButton
            size="header"
            icon={<Plus size={16} />}
            label={t('panels.layers.add_layer')}
            onClick={() => void handleAddLayer()}
            testId="add-layer-tab"
          />
        </div>
      )}

      {/* Per-layer context menu (ported from the layer table rows) */}
      {contextMenu && (() => {
        const ctxLayer = project.layers.find((l) => l.id === contextMenu.layerId);
        if (!ctxLayer) return null;
        return (
          <ContextMenu
            x={contextMenu.x}
            y={contextMenu.y}
            items={buildLayerContextMenuItems(t, ctxLayer, project.objects, {
              toggleEnabled: (layerId, enabled) => void updateLayer(layerId, { enabled }),
              toggleVisible: (layerId, visible) => void handleToggleVisible(layerId, visible),
              selectObjects,
              selectedObjectIds,
              moveSelectedObjects: (layerId) => void reassignLayer(selectedObjectIds, layerId),
              colorDefault: !ctxLayer.is_tool_layer && ctxLayer.entries.length === 1 && profile && profile.id === project.machine_profile_id
                ? {
                  speed: formatSpeedForDisplay(ctxLayer.entries[0].speed_mm_min, displayUnit, speedTimeUnit) + ' ' + speedUnitLabel(displayUnit, speedTimeUnit),
                  saved: !!colorDefault(profile.id, ctxLayer.color_tag, ctxLayer.entries[0].operation),
                  change(clear) {
                    try { setColorDefault(profile.id, ctxLayer.color_tag, ctxLayer.entries[0], clear); }
                    catch (error) { notifySettingsError(error); }
                  },
                } : undefined,
              copySettings: (layer) => { if (!layer.is_tool_layer) copyLayerSettings(layer.id); },
              pasteSettings: (layerId) => void pasteLayerSettings(layerId),
              startRename: (layerId) => {
                const layer = project.layers.find((l) => l.id === layerId);
                setRenamingLayerId(layerId);
                setRenameValue(layer?.name ?? '');
              },
              hasClipboard: layerSettingsClipboard !== null && layerSettingsClipboard.length > 0,
              disableAllButThis: (layerId) => void setAllLayersEnabled({ kind: ONLY_THIS_ON, keep: layerId }),
              hideAllButThis: (layerId) => void setAllLayersVisible({ kind: ONLY_THIS_ON, keep: layerId }),
              flashLayer: (layerId) => flashLayer(layerId),
              deleteLayer: (layerId) => void removeLayer(layerId),
              toggleLockObjects: (layerId) => {
                const layerObjs = project.objects.filter((o) => o.layer_id === layerId);
                if (layerObjs.length === 0) return;
                const ids = layerObjs.map((o) => o.id);
                if (layerObjs.every((o) => o.locked)) void unlockObjects(ids);
                else void lockObjects(ids);
              },
            })}
            onClose={() => setContextMenu(null)}
          />
        );
      })()}

      {/* Strip background menu: enable/show all, sort cuts last */}
      {stripMenu && (
        <ContextMenu
          x={stripMenu.x}
          y={stripMenu.y}
          items={buildLayerListHeaderMenuItems(t, {
            setAllLayersEnabled: (mode) => void setAllLayersEnabled(mode),
            setAllLayersVisible: (mode) => void setAllLayersVisible(mode),
            sortLayersCutLast: () => void sortLayersCutLast(),
          })}
          onClose={() => setStripMenu(null)}
        />
      )}

      {/* Double-click: full per-layer cut settings editor */}
      {editingLayerId && (
        <CutSettingsEditor
          layerId={editingLayerId}
          onClose={() => setEditingLayerId(null)}
          onSwitchLayer={(newId) => setEditingLayerId(newId)}
        />
      )}
    </div>
  );
}

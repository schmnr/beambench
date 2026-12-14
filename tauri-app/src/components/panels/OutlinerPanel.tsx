import { useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  Barcode,
  ChevronDown,
  ChevronRight,
  Circle,
  Copy,
  Eye,
  EyeOff,
  GripVertical,
  Group,
  Image as ImageIcon,
  Lock,
  PenTool,
  Pentagon,
  Square,
  Star,
  Type,
  Unlock,
} from '../../icons';
import { useProjectStore } from '../../stores/projectStore';
import { objectContentKind, type ContentKind } from '../../commands/selectionContext';
import { layerMatchesKind } from '../../stores/layerFamilyResolver';
import { topLevelArrangementObjectId } from '../../utils/arrangementSelection';
import { useUiStore } from '../../stores/uiStore';
import type { Layer, Project, ProjectObject } from '../../types/project';
import { INSPECTOR_CARD_CLASS, INSPECTOR_HELP_TEXT_CLASS } from '../shared/panelAppearance';
import { WIDE_INSPECTOR_CARD_CLASS } from '../shared/panelAppearance';
import { ColorDot } from '../shared/ColorDot';
import { EmptyState } from '../shared/EmptyState';
import { IconToggleButton } from '../shared/IconToggleButton';
import { Tooltip } from '../shared/Tooltip';
import { usePanelHost } from '../../panels';
import {
  displayLayerName,
  layerOperation,
  operationDisplayLabel,
} from '../layers/layerNaming';
import { LayerModeIcon } from '../layers/LayerModeIcon';

type DragState =
  | { kind: 'layer'; layerId: string }
  | { kind: 'object'; rootId: string; objectIds: string[]; contentKinds: Set<ContentKind> };

function blockedDropMessage(kinds: Set<ContentKind>, layer: Layer) {
  for (const kind of kinds) {
    if (!layerMatchesKind(layer, kind)) {
      if (kinds.size > 1) return 'errors.move_images_separately';
      return kind === 'raster' ? 'errors.images_need_image_layer' : 'errors.image_layer_images_only';
    }
  }
  return null;
}

type DropState =
  | { kind: 'blocked'; message: NonNullable<ReturnType<typeof blockedDropMessage>> }
  | { kind: 'layer'; layerId: string; edge: 'before' | 'after' | 'inside' }
  | { kind: 'object'; objectId: string; edge: 'before' | 'after' }
  | null;

type RenameState = {
  kind: 'layer' | 'object';
  id: string;
  value: string;
} | null;

const OUTLINER_DATA_TYPE = 'application/x-beambench-outliner';

function childObjectIds(project: Project): Set<string> {
  const ids = new Set<string>();
  for (const object of project.objects) {
    if (object.data.type !== 'group') continue;
    for (const childId of object.data.children) ids.add(childId);
  }
  return ids;
}

function objectAndDescendantIds(project: Project, objectId: string): string[] {
  const ids: string[] = [];
  const seen = new Set<string>();
  const visit = (id: string) => {
    if (seen.has(id)) return;
    const object = project.objects.find((candidate) => candidate.id === id);
    if (!object) return;
    seen.add(id);
    ids.push(id);
    if (object.data.type === 'group') object.data.children.forEach(visit);
  };
  visit(objectId);
  return ids;
}

export function topLevelObjectsForLayer(project: Project, layerId: string): ProjectObject[] {
  const children = childObjectIds(project);
  return project.objects
    .filter((object) => object.layer_id === layerId && !children.has(object.id))
    .sort((a, b) => b.z_index - a.z_index);
}

export function resolveLayerDropIndex(
  layers: Layer[],
  movingLayerId: string,
  targetLayerId: string,
  edge: 'before' | 'after',
): number {
  const remaining = layers.filter((layer) => layer.id !== movingLayerId);
  const targetIndex = remaining.findIndex((layer) => layer.id === targetLayerId);
  if (targetIndex < 0) return layers.findIndex((layer) => layer.id === movingLayerId);
  return targetIndex + (edge === 'after' ? 1 : 0);
}

export function resolveObjectDropBeforeId(
  project: Project,
  movingObjectIds: string[],
  targetObjectId: string,
  edge: 'before' | 'after',
): string | null {
  const target = project.objects.find((object) => object.id === targetObjectId);
  if (!target) return null;
  const moving = new Set(movingObjectIds);
  const remaining = topLevelObjectsForLayer(project, target.layer_id)
    .filter((object) => !moving.has(object.id));
  const targetIndex = remaining.findIndex((object) => object.id === targetObjectId);
  if (targetIndex < 0) return null;
  const nextRoot = remaining[targetIndex + (edge === 'after' ? 1 : 0)];
  if (!nextRoot) return null;
  return objectAndDescendantIds(project, nextRoot.id)
    .map((id) => project.objects.find((object) => object.id === id))
    .filter((object): object is ProjectObject => Boolean(object))
    .sort((a, b) => b.z_index - a.z_index)[0]?.id ?? nextRoot.id;
}

function ObjectTypeIcon({ object }: { object: ProjectObject }) {
  const props = { size: 14, strokeWidth: 1.8 };
  switch (object.data.type) {
    case 'raster_image': return <ImageIcon {...props} />;
    case 'vector_path': return <PenTool {...props} />;
    case 'shape': return object.data.kind === 'ellipse' ? <Circle {...props} /> : <Square {...props} />;
    case 'star': return <Star {...props} />;
    case 'text': return <Type {...props} />;
    case 'polygon': return <Pentagon {...props} />;
    case 'barcode': return <Barcode {...props} />;
    case 'group': return <Group {...props} />;
    case 'virtual_clone': return <Copy {...props} />;
  }
}

/** Mockup `--accent-soft`: 0.14 in dark, 0.10 in light (as the shared context menu). */
const ACCENT_SOFT = "bg-bb-accent/[0.14] [html[data-theme='light']_&]:bg-bb-accent/10";

/** Mockup `.tree div`: 26 px rows, 6 px radius, 7 px gap, inset from the card edge. */
const ROW_CLASS = 'group relative mx-1.5 flex h-[26px] items-center gap-[7px] rounded-[6px] pr-1.5 text-label transition-colors';

/** Mockup `.o` rows start 30 px in: 8 px row padding plus 22 px per level. */
const objectIndent = (depth: number) => `${8 + depth * 22}px`;

/** Before/after drop line on a row: 2 px in the accent colour. */
function DropLine({ edge }: { edge: 'before' | 'after' }) {
  return (
    <span
      data-outliner-drop-line
      className={`absolute left-2 right-2 h-0.5 bg-bb-accent ${edge === 'before' ? 'top-0' : 'bottom-0'}`}
    />
  );
}

/** Mockup layer colour mark: a 9 px square with a 3 px radius. */
const LAYER_MARK_SHAPE = 'square' as const;

/** Group and layer expand chevron: a quiet 22 px button sized to fit the 26 px row. */
const CHEVRON_CLASS = 'flex h-[22px] w-[18px] shrink-0 items-center justify-center rounded-[6px] text-bb-text-muted hover:bg-bb-hover hover:text-bb-text';

function dropEdgeForRow(event: React.DragEvent<HTMLElement>): 'before' | 'after' {
  const bounds = event.currentTarget.getBoundingClientRect();
  return event.clientY < bounds.top + bounds.height / 2 ? 'before' : 'after';
}

export function OutlinerPanel() {
  const { t } = useTranslation();
  const { orientation } = usePanelHost();
  const project = useProjectStore((state) => state.project);
  const selectedLayerId = useProjectStore((state) => state.selectedLayerId);
  const selectedObjectIds = useProjectStore((state) => state.selectedObjectIds);
  const selectLayer = useProjectStore((state) => state.selectLayer);
  const selectObjects = useProjectStore((state) => state.selectObjects);
  const toggleObjectSelection = useProjectStore((state) => state.toggleObjectSelection);
  const updateLayer = useProjectStore((state) => state.updateLayer);
  const updateObject = useProjectStore((state) => state.updateObject);
  const lockObjects = useProjectStore((state) => state.lockObjects);
  const unlockObjects = useProjectStore((state) => state.unlockObjects);
  const reorderLayer = useProjectStore((state) => state.reorderLayer);
  const moveObjectsInOutliner = useProjectStore((state) => state.moveObjectsInOutliner);
  const workspaceMode = useUiStore((state) => state.workspaceMode);
  const [collapsedLayers, setCollapsedLayers] = useState<Set<string>>(() => new Set());
  const [expandedGroups, setExpandedGroups] = useState<Set<string>>(() => new Set());
  const [drag, setDrag] = useState<DragState | null>(null);
  const dragRef = useRef<DragState | null>(null);
  const [drop, setDrop] = useState<DropState>(null);
  const [rename, setRename] = useState<RenameState>(null);
  const editable = workspaceMode === 'design';

  const objectsById = useMemo(
    () => new Map(project?.objects.map((object) => [object.id, object]) ?? []),
    [project?.objects],
  );

  if (!project) {
    return <div className="m-2"><EmptyState title={t('panels.empty.no_project')} /></div>;
  }

  const toggleExpanded = (current: Set<string>, id: string, setter: (next: Set<string>) => void) => {
    const next = new Set(current);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    setter(next);
  };

  const finishDrag = () => {
    dragRef.current = null;
    setDrag(null);
    setDrop(null);
  };

  const commitRename = async () => {
    if (!rename) return;
    const value = rename.value.trim();
    if (!value) {
      setRename(null);
      return;
    }
    const currentName = rename.kind === 'layer'
      ? project.layers.find((layer) => layer.id === rename.id)?.name
      : project.objects.find((object) => object.id === rename.id)?.name;
    if (currentName === value) {
      setRename(null);
      return;
    }
    const updated = rename.kind === 'layer'
      ? await updateLayer(rename.id, { name: value })
      : await updateObject(rename.id, { name: value });
    if (updated !== false) setRename(null);
  };

  const renameInput = (target: Exclude<RenameState, null>) => (
    <input
      autoFocus
      className="h-[22px] min-w-0 flex-1 rounded-[6px] bg-bb-input px-1.5 text-label text-bb-text shadow-[inset_0_0_0_1px_rgb(var(--bb-accent))] outline-none"
      value={target.value}
      aria-label={`${t('common.rename')}: ${target.value}`}
      data-testid={`outliner-${target.kind}-rename-input`}
      onFocus={(event) => event.currentTarget.select()}
      onChange={(event) => setRename({ ...target, value: event.target.value })}
      onClick={(event) => event.stopPropagation()}
      onDoubleClick={(event) => event.stopPropagation()}
      onBlur={() => { void commitRename(); }}
      onKeyDown={(event) => {
        event.stopPropagation();
        if (event.key === 'Enter') {
          event.preventDefault();
          event.currentTarget.blur();
        } else if (event.key === 'Escape') {
          event.preventDefault();
          setRename(null);
        }
      }}
    />
  );

  const startObjectDrag = (event: React.DragEvent, object: ProjectObject) => {
    if (!editable) return;
    const selection = selectedObjectIds.includes(object.id) && selectedObjectIds.length > 1
      ? selectedObjectIds
      : [object.id];
    event.stopPropagation();
    event.dataTransfer.effectAllowed = 'move';
    event.dataTransfer.setData(OUTLINER_DATA_TYPE, object.id);
    const roots = [...new Set(selection.map((id) => topLevelArrangementObjectId(project, id)))];
    const contentKinds = new Set<ContentKind>();
    for (const id of roots.flatMap((root) => objectAndDescendantIds(project, root))) {
      const member = objectsById.get(id);
      if (member && member.data.type !== 'group') contentKinds.add(objectContentKind(member.data, project.objects));
    }
    const nextDrag: DragState = { kind: 'object', rootId: object.id, objectIds: roots, contentKinds };
    dragRef.current = nextDrag;
    setDrag(nextDrag);
  };

  const showBlockedDrop = (event: React.DragEvent, kinds: Set<ContentKind>, layer: Layer) => {
    const message = blockedDropMessage(kinds, layer);
    if (!message) return false;
    event.stopPropagation();
    event.dataTransfer.dropEffect = 'none';
    setDrop({ kind: 'blocked', message });
    return true;
  };

  const moveObjectBlock = async (
    layer: Layer,
    beforeObjectId: string | null,
  ) => {
    const activeDrag = dragRef.current ?? drag;
    if (activeDrag?.kind !== 'object') return;
    finishDrag();
    if (blockedDropMessage(activeDrag.contentKinds, layer)) return;
    await moveObjectsInOutliner(activeDrag.objectIds, layer.id, beforeObjectId);
  };

  const renderObject = (object: ProjectObject, layer: Layer, depth: number, topLevel: boolean): React.ReactNode => {
    const isGroup = object.data.type === 'group';
    const groupChildren = object.data.type === 'group' ? object.data.children : [];
    const expanded = isGroup && expandedGroups.has(object.id);
    const selected = selectedObjectIds.includes(object.id);
    const dropOnObject = drop?.kind === 'object' && drop.objectId === object.id;
    const descendantIds = objectAndDescendantIds(project, object.id);

    return (
      <div key={object.id}>
        <div
          className={`${ROW_CLASS} ${
            selected
              ? `${ACCENT_SOFT} text-bb-text`
              : 'text-bb-text-muted hover:bg-bb-hover hover:text-bb-text'
          } ${drag?.kind === 'object' && drag.rootId === object.id ? 'opacity-45' : ''}`}
          style={{ paddingLeft: objectIndent(depth) }}
          role="treeitem"
          aria-selected={selected}
          aria-expanded={isGroup ? expanded : undefined}
          tabIndex={0}
          draggable={editable && topLevel && !(rename?.kind === 'object' && rename.id === object.id)}
          data-testid={`outliner-object-${object.id}`}
          onDragStart={(event) => startObjectDrag(event, object)}
          onDragEnd={finishDrag}
          onDragOver={(event) => {
            const activeDrag = dragRef.current ?? drag;
            if (activeDrag?.kind !== 'object') return;
            if (showBlockedDrop(event, activeDrag.contentKinds, layer)) return;
            if (!topLevel || activeDrag.objectIds.includes(object.id)) return;
            event.preventDefault();
            event.stopPropagation();
            event.dataTransfer.dropEffect = 'move';
            setDrop({ kind: 'object', objectId: object.id, edge: dropEdgeForRow(event) });
          }}
          onDrop={topLevel ? (event) => {
            const activeDrag = dragRef.current ?? drag;
            if (activeDrag?.kind !== 'object') return;
            event.preventDefault();
            event.stopPropagation();
            const edge = dropOnObject ? drop.edge : dropEdgeForRow(event);
            const beforeId = resolveObjectDropBeforeId(project, activeDrag.objectIds, object.id, edge);
            if (activeDrag.objectIds.includes(object.id)) return finishDrag();
            void moveObjectBlock(layer, beforeId);
          } : undefined}
          onClick={(event) => {
            if (!object.visible) return;
            selectLayer(object.layer_id);
            if (event.shiftKey || event.metaKey || event.ctrlKey) toggleObjectSelection(object.id);
            else selectObjects([object.id]);
          }}
          onKeyDown={(event) => {
            // Keys pressed on the row's own buttons (expand, eye, lock) belong to them.
            if (event.target !== event.currentTarget) return;
            if (event.key === 'F2' && editable) {
              event.preventDefault();
              setRename({ kind: 'object', id: object.id, value: object.name });
              return;
            }
            if (event.key === 'Enter' || event.key === ' ') {
              event.preventDefault();
              if (object.visible) {
                selectLayer(object.layer_id);
                selectObjects([object.id]);
              }
            }
          }}
        >
          {dropOnObject && <DropLine edge={drop.edge} />}
          {editable && topLevel ? <GripVertical size={13} className="shrink-0 text-bb-text-dim/60" /> : <span className="w-[13px] shrink-0" />}
          {isGroup ? (
            <button
              type="button"
              className={CHEVRON_CLASS}
              aria-label={expanded ? t('panels.outliner.collapse_group') : t('panels.outliner.expand_group')}
              onClick={(event) => {
                event.stopPropagation();
                toggleExpanded(expandedGroups, object.id, setExpandedGroups);
              }}
            >
              {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
            </button>
          ) : <span className="w-[18px] shrink-0" />}
          <span className="shrink-0 text-bb-text-muted"><ObjectTypeIcon object={object} /></span>
          {rename?.kind === 'object' && rename.id === object.id
            ? renameInput(rename)
            : (
              <Tooltip label={editable ? `${object.name} · ${t('common.rename')}` : object.name}>
                <span
                  className={`min-w-0 flex-1 truncate ${object.visible ? '' : 'opacity-55'}`}
                  onDoubleClick={(event) => {
                    if (!editable) return;
                    event.stopPropagation();
                    setRename({ kind: 'object', id: object.id, value: object.name });
                  }}
                >
                  {object.name}
                </span>
              </Tooltip>
            )}
          {editable && (
            <div className={`flex shrink-0 items-center ${selected || !object.visible || object.locked ? 'opacity-100' : 'opacity-0 group-hover:opacity-100 group-focus-within:opacity-100'}`}>
              <IconToggleButton
                size="row"
                announcePressed={false}
                active={!object.visible}
                label={t(object.visible ? 'panels.outliner.hide_named' : 'panels.outliner.show_named', { name: object.name })}
                icon={<EyeOff size={13} />}
                inactiveIcon={<Eye size={13} />}
                onClick={(event) => {
                  event.stopPropagation();
                  void updateObject(object.id, { visible: !object.visible });
                }}
              />
              <IconToggleButton
                size="row"
                announcePressed={false}
                active={object.locked}
                label={t(object.locked ? 'panels.outliner.unlock_named' : 'panels.outliner.lock_named', { name: object.name })}
                icon={<Lock size={13} />}
                inactiveIcon={<Unlock size={13} />}
                onClick={(event) => {
                  event.stopPropagation();
                  if (object.locked) void unlockObjects(descendantIds);
                  else void lockObjects(descendantIds);
                }}
              />
            </div>
          )}
        </div>
        {isGroup && expanded && groupChildren
          .map((childId) => objectsById.get(childId))
          .filter((child): child is ProjectObject => Boolean(child))
          .sort((a, b) => b.z_index - a.z_index)
          .map((child) => renderObject(child, layer, depth + 1, false))}
      </div>
    );
  };

  return (
    <section
      className={`${orientation === 'wide' ? WIDE_INSPECTOR_CARD_CLASS : INSPECTOR_CARD_CLASS} relative flex min-h-0 flex-col`}
      data-testid="outliner-panel"
    >
      {drop?.kind === 'blocked' && (
        <div role="status" className="pointer-events-none absolute inset-x-2 top-2 z-10 rounded-bb-control border border-bb-warning-border bg-bb-warning-bg px-2.5 py-1.5 text-label text-bb-warning-fg shadow-bb-popover">
          {t(drop.message)}
        </div>
      )}
      <header className="flex flex-col gap-0.5 px-3.5 pb-1.5 pt-[9px]">
        <h4 className="m-0 text-label font-medium text-bb-text-muted">
          {t('panels.outliner.summary', { layers: project.layers.length, objects: project.objects.length })}
        </h4>
        {editable && orientation !== 'wide' && (
          <p className={`m-0 ${INSPECTOR_HELP_TEXT_CLASS}`} data-testid="outliner-help">
            {t('panels.outliner.help', {
              defaultValue: 'Drag to reorder or move. Double-click to rename. Hidden objects stay here so you can restore them.',
            })}
          </p>
        )}
      </header>
      <div
        className={orientation === 'wide' ? 'bb-bottom-outliner-tree min-h-0 flex-1' : 'min-h-0 flex-1 overflow-auto pb-1.5 pt-1'}
        role="tree"
        onDragOver={() => setDrop(null)}
        onDragLeave={(event) => {
          if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setDrop(null);
        }}
        aria-label={t('panels.registry.outliner')}
      >
        {project.layers.map((layer) => {
          const objects = topLevelObjectsForLayer(project, layer.id);
          const expanded = !collapsedLayers.has(layer.id);
          const active = selectedLayerId === layer.id;
          const dropOnLayer = drop?.kind === 'layer' && drop.layerId === layer.id;
          const operation = layerOperation(layer);
          const visibleName = displayLayerName(layer);
          return (
            <div key={layer.id} data-outliner-layer-group className={orientation === 'wide' ? 'pt-1' : undefined}>
              <div
                className={`${ROW_CLASS} pl-2 ${
                  active ? `${ACCENT_SOFT} text-bb-text` : 'text-bb-text-soft hover:bg-bb-hover hover:text-bb-text'
                } ${drag?.kind === 'layer' && drag.layerId === layer.id ? 'opacity-45' : ''} ${dropOnLayer && drop.edge === 'inside' ? `${ACCENT_SOFT} shadow-[inset_0_0_0_1px_rgb(var(--bb-accent))]` : ''}`}
                role="treeitem"
                data-testid={`outliner-layer-${layer.id}`}
                aria-expanded={expanded}
                aria-selected={active}
                tabIndex={0}
                draggable={editable && !(rename?.kind === 'layer' && rename.id === layer.id)}
                onDragStart={(event) => {
                  if (!editable) return;
                  event.dataTransfer.effectAllowed = 'move';
                  event.dataTransfer.setData(OUTLINER_DATA_TYPE, layer.id);
                  const nextDrag: DragState = { kind: 'layer', layerId: layer.id };
                  dragRef.current = nextDrag;
                  setDrag(nextDrag);
                }}
                onDragEnd={finishDrag}
                onDragOver={(event) => {
                  const activeDrag = dragRef.current ?? drag;
                  if (!activeDrag) return;
                  if (activeDrag.kind === 'object' && showBlockedDrop(event, activeDrag.contentKinds, layer)) return;
                  event.stopPropagation();
                  event.preventDefault();
                  event.dataTransfer.dropEffect = 'move';
                  if (activeDrag.kind === 'layer') {
                    if (activeDrag.layerId === layer.id) return;
                    setDrop({ kind: 'layer', layerId: layer.id, edge: dropEdgeForRow(event) });
                  } else {
                    setDrop({ kind: 'layer', layerId: layer.id, edge: 'inside' });
                  }
                }}
                onDrop={(event) => {
                  const activeDrag = dragRef.current ?? drag;
                  if (!activeDrag) return;
                  event.preventDefault();
                  if (activeDrag.kind === 'layer') {
                    if (activeDrag.layerId !== layer.id) {
                      const edge = dropOnLayer && drop.edge !== 'inside' ? drop.edge : dropEdgeForRow(event);
                      void reorderLayer(activeDrag.layerId, resolveLayerDropIndex(project.layers, activeDrag.layerId, layer.id, edge));
                    }
                    finishDrag();
                    return;
                  }
                  const movingExpanded = new Set(activeDrag.objectIds.flatMap((id) => objectAndDescendantIds(project, id)));
                  const firstRemaining = objects.find((object) => !movingExpanded.has(object.id));
                  const beforeId = firstRemaining
                    ? objectAndDescendantIds(project, firstRemaining.id)
                      .map((id) => project.objects.find((object) => object.id === id))
                      .filter((object): object is ProjectObject => Boolean(object))
                      .sort((a, b) => b.z_index - a.z_index)[0]?.id ?? firstRemaining.id
                    : null;
                  void moveObjectBlock(layer, beforeId);
                }}
                onClick={() => selectLayer(layer.id)}
                onKeyDown={(event) => {
                  // Keys pressed on the row's own buttons (expand, eye) belong to them.
                  if (event.target !== event.currentTarget) return;
                  if (event.key === 'F2' && editable) {
                    event.preventDefault();
                    setRename({ kind: 'layer', id: layer.id, value: visibleName });
                    return;
                  }
                  if (event.key === 'Enter' || event.key === ' ') {
                    event.preventDefault();
                    selectLayer(layer.id);
                  }
                }}
              >
                {dropOnLayer && drop.edge !== 'inside' && <DropLine edge={drop.edge} />}
                {editable ? <GripVertical size={13} className="shrink-0 text-bb-text-dim/60" /> : <span className="w-[13px] shrink-0" />}
                <button
                  type="button"
                  className={CHEVRON_CLASS}
                  aria-label={expanded ? t('panels.outliner.collapse_layer') : t('panels.outliner.expand_layer')}
                  onClick={(event) => {
                    event.stopPropagation();
                    toggleExpanded(collapsedLayers, layer.id, setCollapsedLayers);
                  }}
                >
                  {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
                </button>
                {/* Mockup colour mark: 9 px, 3 px radius, control-border ring. Layer colour is data. */}
                <ColorDot color={layer.color_tag} size={9} shape={LAYER_MARK_SHAPE} />
                <Tooltip label={operationDisplayLabel(operation)}>
                  <span
                    className="flex shrink-0 items-center text-bb-text-muted"
                    role="img"
                    aria-label={`${t('panels.layers.header.mode')}: ${operationDisplayLabel(operation)}`}
                  >
                    <LayerModeIcon operation={operation} size={14} testId={`outliner-mode-${operation}`} />
                  </span>
                </Tooltip>
                {rename?.kind === 'layer' && rename.id === layer.id
                  ? renameInput(rename)
                  : (
                    <Tooltip label={editable ? `${visibleName} · ${t('common.rename')}` : visibleName}>
                      <span
                        className={`min-w-0 flex-1 truncate font-medium ${layer.visible ? '' : 'opacity-55'}`}
                        onDoubleClick={(event) => {
                          if (!editable) return;
                          event.stopPropagation();
                          setRename({ kind: 'layer', id: layer.id, value: visibleName });
                        }}
                      >
                        {visibleName}
                      </span>
                    </Tooltip>
                  )}
                <span className="shrink-0 rounded-full bg-bb-track px-1.5 text-hint leading-4 tabular-nums text-bb-text-muted">{objects.length}</span>
                {editable && (
                  <IconToggleButton
                    size="row"
                    announcePressed={false}
                    active={!layer.visible}
                    label={t(layer.visible ? 'panels.outliner.hide_named' : 'panels.outliner.show_named', { name: visibleName })}
                    icon={<EyeOff size={14} />}
                    inactiveIcon={<Eye size={14} />}
                    onClick={(event) => {
                      event.stopPropagation();
                      void updateLayer(layer.id, { visible: !layer.visible });
                    }}
                  />
                )}
              </div>
              {expanded && (
                <div role="group">
                  {objects.length > 0
                    ? objects.map((object) => renderObject(object, layer, 1, true))
                    : <div className="mx-1.5 h-[26px] pl-[75px] text-hint leading-[26px] text-bb-text-dim">{t('panels.outliner.empty_layer')}</div>}
                </div>
              )}
            </div>
          );
        })}
      </div>
    </section>
  );
}

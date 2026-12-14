import { useTranslation } from 'react-i18next';
import { useProjectStore } from '../../stores/projectStore';
import type { Layer, Project, ProjectObject } from '../../types/project';
import { INSPECTOR_HELP_TEXT_CLASS } from '../shared/panelAppearance';
import { Select } from '../shared/Select';
import type { SelectOption } from '../shared/Select';
import { ColorDot } from '../shared/ColorDot';
import { displayLayerName, layerOperation } from '../layers/layerNaming';
import { collectGroupDescendantIds } from '../../utils/arrangementSelection';

const MIXED_LAYER_VALUE = '__mixed_layer__';
/** The layer colour mark (mockup: 9 px, 3 px radius); layer colours are data, drawn only as dots. */
const LAYER_MARK_SIZE = 9;
const LAYER_MARK_SHAPE = 'square' as const;

function isRasterObject(object: ProjectObject): boolean {
  return object.data.type === 'raster_image';
}

function layerAcceptsSelection(layer: Layer, objects: ProjectObject[]): boolean {
  if (layer.is_tool_layer) return true;
  const selectionKinds = new Set(objects.map(isRasterObject));
  if (selectionKinds.size !== 1) return false;
  const imageLayer = layer.entries[0]?.operation === 'image';
  return selectionKinds.has(true) ? imageLayer : !imageLayer;
}

/**
 * What the selection puts on a layer. A group is only a frame, so it stands
 * for the artwork inside it; an empty group stands for itself.
 */
function selectionArtwork(project: Project, objects: ProjectObject[]): ProjectObject[] {
  const artwork = new Map<string, ProjectObject>();
  for (const object of objects) {
    if (object.data.type !== 'group') {
      artwork.set(object.id, object);
      continue;
    }
    for (const memberId of collectGroupDescendantIds(project, object.id)) {
      const member = project.objects.find((candidate) => candidate.id === memberId);
      if (member && member.data.type !== 'group') artwork.set(member.id, member);
    }
  }
  return artwork.size > 0 ? [...artwork.values()] : objects;
}

interface SelectionLayerControlProps {
  objects: ProjectObject[];
}

export function SelectionLayerControl({ objects }: SelectionLayerControlProps) {
  const { t } = useTranslation();
  const project = useProjectStore((state) => state.project);
  const reassignLayer = useProjectStore((state) => state.reassignLayer);

  if (!project || objects.length === 0) return null;

  // Moving a group moves its artwork, so the artwork decides what is shown.
  const objectIds = objects.map((object) => object.id);
  const artwork = selectionArtwork(project, objects);
  const layerIds = [...new Set(artwork.map((object) => object.layer_id))];
  const selectedLayerId = layerIds.length === 1 ? layerIds[0] : MIXED_LAYER_VALUE;
  const compatibleLayers = project.layers.filter((layer) => layerAcceptsSelection(layer, artwork));
  const operationLabel = (layer: Layer) => t(
    `panels.machine.material_library.operation.${layerOperation(layer)}`,
  );

  const options: SelectOption[] = [
    ...(selectedLayerId === MIXED_LAYER_VALUE
      ? [{ value: MIXED_LAYER_VALUE, label: t('panels.properties.mixed'), disabled: true }]
      : []),
    ...compatibleLayers.map((layer) => ({
      value: layer.id,
      label: displayLayerName(layer),
      secondary: operationLabel(layer),
      adornment: <ColorDot color={layer.color_tag} size={LAYER_MARK_SIZE} shape={LAYER_MARK_SHAPE} />,
    })),
  ];

  // When the current layer is not offered, a native select showed its first option; so does this one.
  const shownValue = options.some((option) => option.value === selectedLayerId)
    ? selectedLayerId
    : options.find((option) => !option.disabled)?.value ?? '';

  return (
    <div className="flex flex-col gap-1" data-testid="selection-layer-control">
      <Select
        label={t('panels.properties.layer')}
        value={shownValue}
        options={options}
        selectClassName="min-w-[170px]"
        onChange={(layerId) => {
          // Re-picking the layer already shown writes nothing, as a native select fired no change.
          if (layerId === MIXED_LAYER_VALUE || layerId === shownValue) return;
          void reassignLayer(objectIds, layerId);
        }}
      />
      <div className={INSPECTOR_HELP_TEXT_CLASS} data-property-helper>
        {t('panels.properties.layer_assignment_help')}
      </div>
    </div>
  );
}

/**
 * Shared fixtures for the Design mode parity tests. Each fixture seeds the
 * stores for one variant of Design mode (a layer mode, a machine, a selection,
 * an armed tool or a modifier session). `renderDesign` mounts the real
 * AppShell with those stores, so every Design surface renders from real
 * components. The test files mock only the Tauri bridge and the canvas
 * renderer (see `DESIGN_MOCKS` in each file).
 *
 * Later stage 3 tasks import these fixtures to enable the parity lines they own.
 */
import type { ReactElement } from 'react';
import { act, cleanup, render, screen } from '@testing-library/react';
import { AppShell } from '../../AppShell';
import { useAppStore } from '../../../../stores/appStore';
import { useMachineStore } from '../../../../stores/machineStore';
import { useMeasurementStore } from '../../../../stores/measurementStore';
import { useNotificationStore } from '../../../../stores/notificationStore';
import { usePreviewStore } from '../../../../stores/previewStore';
import { useProjectStore } from '../../../../stores/projectStore';
import { useUiStore } from '../../../../stores/uiStore';
import { useArtLibraryStore } from '../../../../stores/artLibraryStore';
import { useCameraStore } from '../../../../stores/cameraStore';
import type { Layer, ProjectObject } from '../../../../types/project';
import type { MachineProfile } from '../../../../types/machine';
import {
  makeAppSettings,
  makeLayer,
  makeMachineProfile,
  makeProject,
  makeProjectObject,
  makeRasterSettings,
  makeStarObjectData,
  makeTextObjectData,
  makeVectorSettings,
} from '../../../../test-utils/projectFixtures';

export type Fixture = () => void;

const initial = {
  app: useAppStore.getState(),
  machine: useMachineStore.getState(),
  measurement: useMeasurementStore.getState(),
  notification: useNotificationStore.getState(),
  preview: usePreviewStore.getState(),
  project: useProjectStore.getState(),
  ui: useUiStore.getState(),
  art: useArtLibraryStore.getState(),
  camera: useCameraStore.getState(),
};

/** Restore every store a fixture touches. Call from `afterEach`. */
export function resetDesignStores() {
  cleanup();
  localStorage.clear();
  useAppStore.setState(initial.app, true);
  useMachineStore.setState(initial.machine, true);
  useMeasurementStore.setState(initial.measurement, true);
  useNotificationStore.setState(initial.notification, true);
  usePreviewStore.setState(initial.preview, true);
  useProjectStore.setState(initial.project, true);
  useUiStore.setState(initial.ui, true);
  useArtLibraryStore.setState(initial.art, true);
  useCameraStore.setState(initial.camera, true);
}

// ---------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------

export const LINE_LAYER_ID = 'layer-line';
export const RECT_ID = 'obj-rect';

export function lineLayerData(overrides: Parameters<typeof makeLayer>[0] = {}): Layer {
  return makeLayer({
    id: LINE_LAYER_ID,
    name: 'Cut Layer',
    operation: 'line',
    color_tag: '#FF0000',
    speed_mm_min: 3000,
    power_percent: 80,
    vector_settings: makeVectorSettings(),
    ...overrides,
  });
}

export function rect(overrides: Partial<ProjectObject> = {}): ProjectObject {
  return makeProjectObject({
    id: RECT_ID,
    name: 'Rect 1',
    layer_id: LINE_LAYER_ID,
    bounds: { min: { x: 10, y: 20 }, max: { x: 60, y: 70 } },
    data: { type: 'shape', kind: 'rectangle', width: 50, height: 50, corner_radius: 0 },
    ...overrides,
  });
}

function seedProject(layers: Layer[], objects: ProjectObject[], selected: string[] = []) {
  useProjectStore.setState({
    project: makeProject({ layers, objects }),
    selectedLayerId: layers[0]?.id ?? null,
    selectedObjectIds: selected,
  });
}

function seedProfile(profile: MachineProfile) {
  useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
}

/** A plain GRBL diode laser: depth maps, overscan and perforation are available. */
export const grblProfile = () => makeMachineProfile({ id: 'grbl', name: 'Diode', firmware_type: 'grbl' });

export const bslProfile = () => makeMachineProfile({
  id: 'bsl',
  name: 'Gweike G3',
  firmware_type: 'bsl',
  galvo: {
    field_width_mm: 110, field_height_mm: 110, swap_xy: false, flip_x: false, flip_y: false,
    sources: [
      {
        id: 'fiber', kind: 'fiber', name: 'MOPA fiber', default_frequency_khz: 30,
        frequency_khz_min: 1, frequency_khz_max: 4000, pulse_widths_ns: [100, 180],
      },
      { id: 'diode', kind: 'diode', name: 'Blue diode', default_frequency_khz: 30, pulse_widths_ns: [] },
    ],
  },
} as Partial<MachineProfile>);

export const jczProfile = () => makeMachineProfile({
  id: 'jcz',
  name: 'JCZ fiber',
  firmware_type: 'jcz',
  galvo: {
    field_width_mm: 110, field_height_mm: 110, swap_xy: false, flip_x: false, flip_y: false,
    sources: [
      {
        id: 'fiber', kind: 'fiber', name: 'Fiber', default_frequency_khz: 30,
        frequency_khz_min: 20, frequency_khz_max: 80, pulse_widths_ns: [100, 200],
      },
    ],
  },
} as Partial<MachineProfile>);

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

export const noProject: Fixture = () => {
  useProjectStore.setState({ project: null, selectedObjectIds: [], selectedLayerId: null });
};

export const emptyProject: Fixture = () => seedProject([], []);

/** One line layer with a rectangle on it, nothing selected. */
export const lineLayer: Fixture = () => {
  seedProfile(grblProfile());
  seedProject([lineLayerData()], [rect()]);
};

export const fillLayer: Fixture = () => {
  seedProfile(grblProfile());
  seedProject([lineLayerData({ name: 'Fill Layer', operation: 'fill', raster_settings: makeRasterSettings(), vector_settings: null })], [rect()]);
};

export const offsetFillLayer: Fixture = () => {
  seedProfile(grblProfile());
  seedProject([lineLayerData({ name: 'Offset Layer', operation: 'offset_fill' })], [rect()]);
};

export const IMAGE_LAYER_ID = 'layer-image';
export const IMAGE_ID = 'obj-image';
export const MASK_ID = 'obj-mask';

function imageObject(masks = false): ProjectObject {
  return makeProjectObject({
    id: IMAGE_ID,
    name: 'Photo',
    layer_id: IMAGE_LAYER_ID,
    data: {
      type: 'raster_image', asset_key: 'asset-1', original_width_px: 100, original_height_px: 100,
      masks: masks ? [{ object_id: MASK_ID, polarity: 'keep_inside' }] : [],
    },
  });
}

function imageLayerData(overrides: Parameters<typeof makeLayer>[0] = {}): Layer {
  return makeLayer({
    id: IMAGE_LAYER_ID,
    name: 'Image Layer',
    operation: 'image',
    color_tag: '#0000FF',
    raster_settings: makeRasterSettings(),
    ...overrides,
  });
}

export const imageLayer: Fixture = () => {
  seedProfile(grblProfile());
  seedProject([imageLayerData()], [imageObject()]);
};

/** A 3D Sliced image layer on a GRBL machine (gantry depth map). */
export const depthMapLayer: Fixture = () => {
  seedProfile(grblProfile());
  const layer = imageLayerData({
    raster_settings: makeRasterSettings({
      mode: 'depth_map', depth_layers: 4, depth_start_layer: 1,
      depth_cleanup: { every_n_passes: 2, whole_image: true, speed_mm_min: 3000, power_percent: 50, line_interval_mm: 0.1 },
    }),
  });
  seedProject([layer], [imageObject()]);
};

export const toolLayer: Fixture = () => {
  seedProfile(grblProfile());
  seedProject([makeLayer({ id: 'layer-tool', name: 'Tool 1', operation: 'tool', is_tool_layer: true, color_tag: '#2A2A2A' })], []);
};

export const multiSubLayer: Fixture = () => {
  seedProfile(grblProfile());
  const layer = lineLayerData();
  layer.entries.push({ ...layer.entries[0], id: 'entry-2', operation: 'fill', raster_settings: makeRasterSettings() });
  seedProject([layer], [rect()]);
};

export const galvoBsl: Fixture = () => {
  seedProfile(bslProfile());
  seedProject([lineLayerData()], [rect()]);
};

export const galvoJcz: Fixture = () => {
  seedProfile(jczProfile());
  seedProject([lineLayerData()], [rect()]);
};

/** No Design control depends on rotary; the shell must render as for a line layer. */
export const rotary: Fixture = () => {
  seedProfile(makeMachineProfile({ id: 'rotary', name: 'Rotary', firmware_type: 'grbl', rotary_enabled: true } as Partial<MachineProfile>));
  seedProject([lineLayerData()], [rect()]);
};

export const rectSelected: Fixture = () => {
  seedProfile(grblProfile());
  seedProject([lineLayerData()], [rect({ data: { type: 'shape', kind: 'rectangle', width: 50, height: 50, corner_radius: 5 } })], [RECT_ID]);
};

export const ellipseSelected: Fixture = () => {
  seedProfile(grblProfile());
  seedProject([lineLayerData()], [rect({ name: 'Ellipse', data: { type: 'shape', kind: 'ellipse', width: 50, height: 50, corner_radius: 0 } })], [RECT_ID]);
};

export const polygonSelected: Fixture = () => {
  seedProfile(grblProfile());
  seedProject([lineLayerData()], [rect({ name: 'Polygon', data: { type: 'polygon', sides: 6, radius: 20 } })], [RECT_ID]);
};

export const starSelected: Fixture = () => {
  seedProfile(grblProfile());
  seedProject([lineLayerData()], [rect({ name: 'Star', data: makeStarObjectData({ dual_radius: true, ratio2: 0.3 }) })], [RECT_ID]);
};

export const TEXT_ID = 'obj-text';
export const PATH_ID = 'obj-path';

export const textSelected: Fixture = () => {
  seedProfile(grblProfile());
  seedProject([lineLayerData()], [rect({ id: TEXT_ID, name: 'Text 1', data: makeTextObjectData({ content: 'Hello' }) })], [TEXT_ID]);
};

/** Text laid out along a guide path, with the advanced shape section open. */
export const textOnPath: Fixture = () => {
  seedProfile(grblProfile());
  seedProject([lineLayerData()], [
    rect({ id: TEXT_ID, name: 'Text 1', data: makeTextObjectData({ on_path: true, layout_mode: 'path', guide_path_id: PATH_ID }) }),
    rect({ id: PATH_ID, name: 'Guide', z_index: 1, data: { type: 'vector_path', path_data: 'M0 0 L10 10', closed: false } }),
  ], [TEXT_ID]);
};

export const imageSelected: Fixture = () => {
  seedProfile(grblProfile());
  seedProject([imageLayerData(), lineLayerData()], [
    imageObject(true),
    rect({ id: MASK_ID, name: 'Mask shape', z_index: 1 }),
  ], [IMAGE_ID]);
  useProjectStore.setState({ selectedLayerId: IMAGE_LAYER_ID });
};

/** An image and a closed vector shape: the image mask section shows. */
export const imageMaskSelected: Fixture = () => {
  seedProfile(grblProfile());
  seedProject([imageLayerData(), lineLayerData()], [imageObject(), rect({ id: MASK_ID, name: 'Mask shape', z_index: 1 })], [IMAGE_ID, MASK_ID]);
};

export const GROUP_ID = 'obj-group';

export const groupSelected: Fixture = () => {
  seedProfile(grblProfile());
  seedProject([lineLayerData()], [
    rect({ id: GROUP_ID, name: 'Group 1', data: { type: 'group', children: ['child-a', 'child-b'] } }),
    rect({ id: 'child-a', name: 'Child A', z_index: 1 }),
    rect({ id: 'child-b', name: 'Child B', z_index: 2 }),
  ], [GROUP_ID]);
};

export const MULTI_IDS = ['obj-a', 'obj-b', 'obj-c'];

/** Three unlocked rectangles: group, align, distribute and booleans are live. */
export const multiSelected: Fixture = () => {
  seedProfile(grblProfile());
  seedProject([lineLayerData()], MULTI_IDS.map((id, i) => rect({
    id, name: `Rect ${i + 1}`, z_index: i,
    bounds: { min: { x: i * 20, y: 0 }, max: { x: i * 20 + 10, y: 10 } },
  })), MULTI_IDS);
};

function armTool(tool: Parameters<ReturnType<typeof useUiStore.getState>['setActiveTool']>[0]) {
  useUiStore.setState({ activeTool: tool, workspaceMode: 'design' });
}

export const nodeTool: Fixture = () => { lineLayer(); armTool('node'); };
export const measureTool: Fixture = () => { lineLayer(); armTool('measure'); };
export const tabsTool: Fixture = () => { rectSelected(); armTool('tabs'); };
export const warpTool: Fixture = () => { rectSelected(); armTool('warp'); useUiStore.setState({ meshDeformMode: 'warp' }); };
export const radiusTool: Fixture = () => { lineLayer(); armTool('radius'); };
export const textTool: Fixture = () => { lineLayer(); armTool('text'); };

function session(kind: 'offset' | 'grid_array' | 'circular_array', ids: string[]) {
  useUiStore.setState({ modifierPropertiesSession: { kind, objectIds: ids } });
}

export const offsetSession: Fixture = () => { rectSelected(); session('offset', [RECT_ID]); };
export const gridArraySession: Fixture = () => { rectSelected(); session('grid_array', [RECT_ID]); };
/** Two objects so the "Object as center" choice is live. */
export const circularArraySession: Fixture = () => {
  multiSelected();
  session('circular_array', MULTI_IDS);
};

/** The Layers panel docked in the bottom zone, which renders it in its wide layout. */
export const wideBottomDock: Fixture = () => {
  lineLayer();
  useUiStore.getState().movePanelBetweenZones('cuts_layers', 'top-right', 'bottom');
  useUiStore.setState((s) => ({ panelLayout: { ...s.panelLayout, bottomPanelHeight: 260 } }));
};

/** Inches as the display unit, for unit-suffixed labels. */
export const inches: Fixture = () => {
  useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches' }) });
};

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

export type DesignPanel = 'cuts_layers' | 'properties' | 'outliner' | 'art_library' | 'notes' | 'connection_diagnostics' | 'material';

export interface RenderDesignOptions {
  /** Bring this docked panel to the front of its zone after mount (adds it to top-right if absent). */
  panel?: DesignPanel;
}

/** Seed the stores with `fixture`, then mount the whole Design shell. */
export async function renderDesign(fixture: Fixture, options: RenderDesignOptions = {}) {
  useUiStore.setState({ workspaceMode: 'design' });
  if (!useAppStore.getState().settings) useAppStore.setState({ settings: makeAppSettings() });
  fixture();
  let result!: ReturnType<typeof render>;
  await act(async () => {
    result = render(<AppShell />);
  });
  if (options.panel) await showDesignPanel(options.panel);
  return result;
}

/** Show a Design panel in the right dock, adding it first when it is not placed. */
export async function showDesignPanel(panel: DesignPanel) {
  await act(async () => {
    const ui = useUiStore.getState();
    const placed = Object.values(ui.panelLayout.zones).some((zone) => zone.panelIds.includes(panel));
    if (!placed) ui.addPanelInstance(panel, 'top-right');
    useUiStore.getState().showPanel(panel);
  });
}

/** Render one surface (a canvas overlay or a dialog part) with a fixture's stores. */
export async function renderSurface(fixture: Fixture, ui: ReactElement) {
  if (!useAppStore.getState().settings) useAppStore.setState({ settings: makeAppSettings() });
  fixture();
  let result!: ReturnType<typeof render>;
  await act(async () => {
    result = render(ui);
  });
  return result;
}

export const button = (name: string | RegExp) => screen.getByRole('button', { name }) as HTMLButtonElement;
export const queryButton = (name: string | RegExp) => screen.queryByRole('button', { name }) as HTMLButtonElement | null;

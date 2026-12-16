import { Profiler } from 'react';
import { act, cleanup, render } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { Canvas } from '../Canvas';
import { makeAppSettings, makeProject } from '../../../test-utils/projectFixtures';
import { useCameraStore } from '../../../stores/cameraStore';
import { useUiStore } from '../../../stores/uiStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useAppStore } from '../../../stores/appStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useResolvedUiThemeStore } from '../../../theme';
import {
  DARK_APP_DARK_BED_THEME,
  DARK_APP_WHITE_BED_THEME,
  LIGHT_APP_WHITE_BED_THEME,
  RULER_FONT,
  type CanvasTheme,
} from '../../../canvas/constants';
import type { RenderParams } from '../../../canvas/CanvasRenderer';

const baseRenders: RenderParams[] = [];
const invalidations = { count: 0 };

vi.mock('../../../hooks/useCanvasSize', () => ({ useCanvasSize: () => ({ width: 800, height: 600 }) }));
vi.mock('../../../canvas/CanvasRenderer', () => ({
  CanvasRenderer: class {
    invalidateBaseScene() { invalidations.count += 1; }
    renderBaseScene(params: RenderParams) { baseRenders.push(params); }
    renderToolOverlay() {}
    setRenderCallback() {}
    ensureCameraOverlayImage() {}
    clearPreviewBitmapCache() {}
    clearImageCache() {}
    dispose() {}
  },
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null), convertFileSrc: (path: string) => path }));

const initialUi = useUiStore.getState();
const initialProject = useProjectStore.getState();
const initialApp = useAppStore.getState();
const initialCamera = useCameraStore.getState();
const initialMachine = useMachineStore.getState();
const initialTheme = useResolvedUiThemeStore.getState();

beforeEach(() => {
  baseRenders.length = 0;
  invalidations.count = 0;
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(new Proxy({}, { get: () => vi.fn() }) as CanvasRenderingContext2D);
  useUiStore.setState({ activeTool: 'select', workspaceMode: 'design' });
  useProjectStore.setState({ project: makeProject(), selectedObjectIds: [] });
  useAppStore.setState({ settings: makeAppSettings({ dark_mode: false }) });
  useResolvedUiThemeStore.setState({ resolved: 'dark' });
});

afterEach(() => {
  cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals();
  useUiStore.setState(initialUi, true);
  useProjectStore.setState(initialProject, true);
  useAppStore.setState(initialApp, true);
  useMachineStore.setState(initialMachine, true);
  useCameraStore.setState(initialCamera, true);
  useResolvedUiThemeStore.setState(initialTheme, true);
});

const lastTheme = (): CanvasTheme | undefined => baseRenders[baseRenders.length - 1]?.theme;

it('repaints the base scene once when the resolved app theme changes', () => {
  render(<Canvas />);
  expect(lastTheme()?.id).toBe(DARK_APP_WHITE_BED_THEME.id);
  const before = baseRenders.length;

  act(() => useResolvedUiThemeStore.setState({ resolved: 'light' }));

  expect(baseRenders.length).toBe(before + 1);
  expect(lastTheme()?.id).toBe(LIGHT_APP_WHITE_BED_THEME.id);
});

it('previews the solved camera placement only on its own frame and restores the saved one', () => {
  const saved = {
    transform: { translation_x: 3, translation_y: 7, scale: 1, rotation_deg: 0 },
    quality_score: 0.6, rmse_mm: 0.65, solved_at: '',
  };
  const frame = { handle_id: 'photo', file_path: '', width_px: 640, height_px: 480, media_type: 'image/png', captured_at: '' };
  useCameraStore.setState({
    refreshOverlayState: vi.fn(), overlayVisible: true,
    overlayState: { frame, alignment: saved, selected_camera_id: 'cam', calibration: null, overlay_ready: true },
  });
  render(<Canvas />);
  const scale = () => baseRenders[baseRenders.length - 1]?.cameraOverlay?.transform.scale;
  expect(scale()).toBe(1);
  const alignment = { ...saved, transform: { ...saved.transform, scale: 0.5 } };
  act(() => useCameraStore.setState({ alignmentPreview: { frameId: 'other', alignment } }));
  expect(scale()).toBe(1);
  act(() => useCameraStore.setState({ alignmentPreview: { frameId: 'photo', alignment } }));
  expect(scale()).toBe(0.5);
  act(() => useCameraStore.setState({ alignmentPreview: null }));
  expect(scale()).toBe(1);
});

it('takes the bed from the dark workspace background switch', () => {
  render(<Canvas />);
  const before = baseRenders.length;
  act(() => useAppStore.setState({ settings: makeAppSettings({ dark_mode: true }) }));
  expect(baseRenders.length).toBeGreaterThan(before);
  expect(lastTheme()?.id).toBe(DARK_APP_DARK_BED_THEME.id);
});

it('does not re-render or repaint for a machine state change while the position marker is hidden', () => {
  useUiStore.setState({ showLastPosition: false });
  let commits = 0;
  render(<Profiler id="canvas" onRender={() => { commits += 1; }}><Canvas /></Profiler>);
  const before = baseRenders.length;
  const commitsBefore = commits;
  act(() => useMachineStore.setState({ sessionState: 'alarm' }));
  act(() => useMachineStore.setState({ sessionState: 'running' }));
  expect(commits).toBe(commitsBefore);
  expect(baseRenders.length).toBe(before);
  expect(baseRenders[baseRenders.length - 1]?.laserMarkerTone).toBeUndefined();
});

it('colours a shown position marker by the machine state', () => {
  useUiStore.setState({ showLastPosition: true });
  useMachineStore.setState({ sessionState: 'ready' });
  render(<Canvas />);
  expect(baseRenders[baseRenders.length - 1]?.laserMarkerTone).toBe('ready');
  act(() => useMachineStore.setState({ sessionState: 'running' }));
  expect(baseRenders[baseRenders.length - 1]?.laserMarkerTone).toBe('running');
  act(() => useMachineStore.setState({ sessionState: 'connecting' }));
  expect(baseRenders[baseRenders.length - 1]?.laserMarkerTone).toBe('neutral');
});

it('loads the ruler font and repaints the base scene once it is available', async () => {
  let resolveLoad: (() => void) | null = null;
  const load = vi.fn(() => new Promise<void>((resolve) => { resolveLoad = resolve; }));
  Object.defineProperty(document, 'fonts', { value: { load }, configurable: true });
  const raf = vi.fn(() => 0);
  vi.stubGlobal('requestAnimationFrame', raf);
  try {
    render(<Canvas />);
    expect(load).toHaveBeenCalledWith(RULER_FONT);
    const before = baseRenders.length;
    const invalidated = invalidations.count;
    const framesBefore = raf.mock.calls.length;
    await act(async () => { resolveLoad?.(); });
    expect(invalidations.count).toBe(invalidated + 1);
    // One repaint is requested for the next frame (frames never fire in this test).
    expect(raf.mock.calls.length).toBe(framesBefore + 1);
    expect(baseRenders.length).toBe(before);
  } finally {
    delete (document as { fonts?: unknown }).fonts;
  }
});

it('tolerates a document without the font loading API', () => {
  expect('fonts' in document).toBe(false);
  expect(() => render(<Canvas />)).not.toThrow();
});

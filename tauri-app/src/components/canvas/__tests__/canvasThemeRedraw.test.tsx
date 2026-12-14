import { act, cleanup, render } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { Canvas } from '../Canvas';
import { makeAppSettings, makeProject } from '../../../test-utils/projectFixtures';
import { useUiStore } from '../../../stores/uiStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useAppStore } from '../../../stores/appStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useResolvedUiThemeStore } from '../../../theme';
import {
  DARK_APP_DARK_BED_THEME,
  DARK_APP_WHITE_BED_THEME,
  LIGHT_APP_WHITE_BED_THEME,
  type CanvasTheme,
} from '../../../canvas/constants';
import type { RenderParams } from '../../../canvas/CanvasRenderer';

const baseRenders: RenderParams[] = [];

vi.mock('../../../hooks/useCanvasSize', () => ({ useCanvasSize: () => ({ width: 800, height: 600 }) }));
vi.mock('../../../canvas/CanvasRenderer', () => ({
  CanvasRenderer: class {
    invalidateBaseScene() {}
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
const initialMachine = useMachineStore.getState();
const initialTheme = useResolvedUiThemeStore.getState();

beforeEach(() => {
  baseRenders.length = 0;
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

it('takes the bed from the dark workspace background switch', () => {
  render(<Canvas />);
  const before = baseRenders.length;
  act(() => useAppStore.setState({ settings: makeAppSettings({ dark_mode: true }) }));
  expect(baseRenders.length).toBeGreaterThan(before);
  expect(lastTheme()?.id).toBe(DARK_APP_DARK_BED_THEME.id);
});

it('does not repaint for a machine state change while the position marker is hidden', () => {
  useUiStore.setState({ showLastPosition: false });
  render(<Canvas />);
  const before = baseRenders.length;
  act(() => useMachineStore.setState({ sessionState: 'alarm' }));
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

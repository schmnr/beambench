import { describe, it, expect, vi, afterEach } from 'vitest';
import { render, screen, cleanup, fireEvent } from '@testing-library/react';
import i18n from '../../../i18n';
import { StatusBar } from '../StatusBar';
import { useProjectStore } from '../../../stores/projectStore';
import { useAppStore } from '../../../stores/appStore';
import { useUiStore } from '../../../stores/uiStore';
import { useMeasurementStore } from '../../../stores/measurementStore';
import { useMachineStore } from '../../../stores/machineStore';
import { makeMachineProfile, makeProject, makeProjectObject } from '../../../test-utils/projectFixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialProjectState = useProjectStore.getState();
const initialAppState = useAppStore.getState();
const initialUiState = useUiStore.getState();
const initialMeasurementState = useMeasurementStore.getState();
const initialMachineState = useMachineStore.getState();

afterEach(() => {
  cleanup();
  useProjectStore.setState(initialProjectState, true);
  useAppStore.setState(initialAppState, true);
  useUiStore.setState(initialUiState, true);
  useMeasurementStore.setState(initialMeasurementState, true);
  useMachineStore.setState(initialMachineState, true);
});

describe('StatusBar', () => {
  it('shows selection bounds when objects selected', () => {
    // use shared typed fixtures instead of partial `as never` payloads.
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        objects: [makeProjectObject({
          id: 'o1',
          name: 'Obj1',
          bounds: { min: { x: 10, y: 20 }, max: { x: 50, y: 60 } },
        })],
      }),
      selectedObjectIds: ['o1'],
    });

    render(<StatusBar />);

    const boundsEl = screen.getByTestId('selection-bounds');
    expect(boundsEl).toBeDefined();
    expect(boundsEl.textContent).toContain('10.0');
    expect(boundsEl.textContent).toContain('1 obj');
  });

  it('shows cursor coordinates relative to a bottom-left machine origin', () => {
    useProjectStore.setState({
      project: makeProject({
        workspace: { bed_width_mm: 400, bed_height_mm: 300, origin: 'bottom_left' },
        layers: [],
        objects: [],
      }),
      selectedObjectIds: [],
    });
    useUiStore.setState({ cursorWorldPos: { x: 25, y: 300 } });

    render(<StatusBar />);

    expect(screen.getByText(/X:\s*25\.0 mm\s*Y:\s*0\.0 mm/)).toBeDefined();
  });

  it('shows galvo cursor coordinates from the middle of the field', () => {
    useMachineStore.setState({
      activeProfileId: 'bsl',
      profiles: [makeMachineProfile({ id: 'bsl', galvo: { field_width_mm: 110, field_height_mm: 110 } as never })],
    });
    useProjectStore.setState({
      project: makeProject({
        workspace: { bed_width_mm: 110, bed_height_mm: 110, origin: 'top_left' },
        layers: [],
        objects: [],
      }),
      selectedObjectIds: [],
    });
    useUiStore.setState({ cursorWorldPos: { x: 65, y: 45 } });

    render(<StatusBar />);

    expect(screen.getByText(/X:\s*10\.0 mm\s*Y:\s*-10\.0 mm/)).toBeDefined();
  });

  it('shows selection bounds relative to a bottom-left machine origin', () => {
    useProjectStore.setState({
      project: makeProject({
        workspace: { bed_width_mm: 400, bed_height_mm: 300, origin: 'bottom_left' },
        layers: [],
        objects: [makeProjectObject({
          id: 'o1',
          bounds: { min: { x: 10, y: 20 }, max: { x: 50, y: 60 } },
        })],
      }),
      selectedObjectIds: ['o1'],
    });

    render(<StatusBar />);

    expect(screen.getByTestId('selection-bounds').textContent)
      .toContain('(10.0, 240.0) to (50.0, 280.0)');
  });

  it('shows no selection bounds when nothing selected', () => {
    useProjectStore.setState({
      project: makeProject({ layers: [], objects: [] }),
      selectedObjectIds: [],
    });

    render(<StatusBar />);

    expect(screen.queryByTestId('selection-bounds')).toBeNull();
  });

  it('does not duplicate workspace and machine controls in the status bar', () => {
    useProjectStore.setState({
      project: makeProject({
        metadata: {
          format_version: '1',
          app_version: '0.1.0',
          project_id: 'p1',
          project_name: 'Status Bar Duplicate',
          created_at: '',
          modified_at: '',
        },
      }),
    });
    useMachineStore.setState({ sessionState: 'ready' });

    render(<StatusBar />);

    for (const label of ['Move', 'Size', 'Rotate', 'Shear', 'Rotary', 'P&C', 'Grid', 'Snap']) {
      expect(screen.queryByRole('button', { name: label })).toBeNull();
    }
    expect(screen.queryByText('Status Bar Duplicate')).toBeNull();
    expect(screen.queryByText('Ready')).toBeNull();
  });

  it('explains the zoom buttons with app tooltips instead of native titles', () => {
    render(<StatusBar />);

    const zoomOut = screen.getByRole('button', { name: i18n.t('status.zoom_out') });
    const zoomFit = screen.getByRole('button', { name: /%$/ });
    const zoomIn = screen.getByRole('button', { name: i18n.t('status.zoom_in') });
    // Drawn icons, not typed characters.
    for (const button of [zoomOut, zoomIn]) {
      expect(button.textContent).toBe('');
      expect(button.querySelector('svg')).not.toBeNull();
    }
    for (const [button, key] of [[zoomOut, 'status.zoom_out'], [zoomFit, 'status.zoom_to_fit'], [zoomIn, 'status.zoom_in']] as const) {
      expect(button.hasAttribute('title')).toBe(false);
      fireEvent.focus(button);
      expect(screen.getByRole('tooltip').textContent).toBe(i18n.t(key));
      fireEvent.blur(button);
    }
  });

  it('shows a fitted zoom as a whole percent', () => {
    useUiStore.setState({ zoom: 61.75000000000001 });
    render(<StatusBar />);
    expect(screen.getByRole('button', { name: /%$/ }).textContent).toBe('62%');
  });

  it('shows the tool hint upright, not in italics', () => {
    useUiStore.setState({ activeTool: 'select' });
    render(<StatusBar />);

    const hint = screen.getByText(i18n.t('status.tool_hint.select'));
    expect(hint.closest('.italic')).toBeNull();
  });

  it('distinguishes node segment trim from the standalone trim tool', () => {
    useUiStore.setState({ activeTool: 'node', nodeSubMode: 'trim' });

    render(<StatusBar />);

    expect(screen.getByText('Click a node-edit segment to trim that segment to intersections')).toBeDefined();
  });

  it('explains the drag gesture while text Box mode is active', () => {
    useUiStore.setState({
      activeTool: 'text',
      textDefaults: {
        ...useUiStore.getState().textDefaults,
        max_width: 100,
      },
    });

    render(<StatusBar />);

    expect(screen.getByText('Choose Point to click and type, or Box to drag a wrapping region.')).toBeDefined();
  });

  it('shows measurement status instead of selection bounds while measuring', () => {
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        objects: [makeProjectObject({
          id: 'o1',
          bounds: { min: { x: 10, y: 20 }, max: { x: 50, y: 60 } },
        })],
      }),
      selectedObjectIds: ['o1'],
    });
    useUiStore.setState({ activeTool: 'measure' });
    useMeasurementStore.getState().setResult({
      kind: 'linear',
      start: { x: 0, y: 0 },
      end: { x: 30, y: 40 },
      dxMm: 30,
      dyMm: 40,
      lengthMm: 50,
      angleDeg: 53.13,
    });

    render(<StatusBar />);

    expect(screen.getByTestId('measurement-status').textContent).toContain('len: 50.0 mm');
    expect(screen.queryByTestId('selection-bounds')).toBeNull();
  });

  it('shows object area in measurement status while hovering geometry', () => {
    useUiStore.setState({ activeTool: 'measure' });
    useMeasurementStore.getState().setHover({
      objectId: 'rect-1',
      objectMetrics: {
        objectId: 'rect-1',
        objectName: 'Measured Rect',
        nodes: 4,
        lines: 4,
        curves: 0,
        perimeterMm: 60,
        widthMm: 20,
        heightMm: 10,
        center: { x: 10, y: 5 },
        closed: true,
        areaMm2: 200,
      },
      segment: {
        start: { x: 0, y: 0 },
        end: { x: 20, y: 0 },
        dxMm: 20,
        dyMm: 0,
        lengthMm: 20,
        angleDeg: 0,
        segmentIndex: 0,
        t: 0.5,
      },
    });

    render(<StatusBar />);

    const status = screen.getByTestId('measurement-status').textContent;
    expect(status).toContain('area: 200.0 mm^2');
    expect(status).toContain('seg: 20.0 mm');
  });
});

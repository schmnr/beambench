import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { open, save } from '@tauri-apps/plugin-dialog';
import {
  galvoFieldCalService,
  type FieldCalPhotoAnalysis,
  type FieldCalSheetPlan,
  type FieldCalSolveResult,
} from '../../services/galvoFieldCalService';
import { GalvoFieldCalibrationDialog } from './GalvoFieldCalibrationDialog';

vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: vi.fn(),
  save: vi.fn(),
}));

const MOCK_PLAN: FieldCalSheetPlan = {
  paper: 'a4',
  sheet: {
    paperW: 210,
    paperH: 297,
    ring: 186,
    perSide: 13,
    ox: 12,
    oy: 63.5,
    boxHalf: 84,
  },
  layout: { n: 9, hx: 63, hy: 63, cx: 70, cy: 70 },
  shortOfField: false,
  expectedTopMm: 126,
  expectedLeftMm: 126,
  expectedDiagonalMm: 178.19,
  burnPaths: [],
  outline: [],
};

const MOCK_SOLVE: FieldCalSolveResult = {
  correction: {
    on: true,
    hx: 63,
    hy: 63,
    px: [0, 63, 0, 0, 0, 0, 0, 0, 0, 0],
    py: [0, 0, 63, 0, 0, 0, 0, 0, 0, 0],
    n: 9,
    gx: new Array(81).fill(0),
    gy: new Array(81).fill(0),
    date: '2026-12-21T21:00:00Z',
    beforeMaxMm: 1.42,
    beforeRmsMm: 0.78,
    afterMaxMm: 0.041,
    afterRmsMm: 0.019,
    scaleXPct: 1.95,
    scaleYPct: -1.48,
    dots: 81,
    basis: '',
  },
  points: [],
};

const MOCK_PHOTO: FieldCalPhotoAnalysis = {
  read: {
    width: 1600,
    height: 1520,
    sheet: true,
    printed: [],
    cameraRmsMm: 0.03,
    corners: [[0, 0], [126, 0], [126, 126], [0, 126]],
    dots: Array.from({ length: 81 }, (_, idx) => ({
      i: idx % 9,
      j: Math.floor(idx / 9),
      x: 100,
      y: 100,
      sx: 10,
      sy: 10,
    })),
    missing: [],
    scan: false,
  },
  detectedPaper: 'a4',
  detectedDpi: null,
  previewJpegBase64: '',
  previewWidth: 0,
  previewHeight: 0,
};

beforeEach(() => {
  vi.spyOn(galvoFieldCalService, 'planSheet').mockResolvedValue(MOCK_PLAN);
  vi.spyOn(galvoFieldCalService, 'saveSheetPdf').mockResolvedValue('/tmp/sheet.pdf');
  vi.spyOn(galvoFieldCalService, 'saveSheetPng').mockResolvedValue('/tmp/sheet.png');
  vi.spyOn(galvoFieldCalService, 'saveBurnSvg').mockResolvedValue('/tmp/burn.svg');
  vi.spyOn(galvoFieldCalService, 'analyzePhoto').mockResolvedValue(MOCK_PHOTO);
  vi.spyOn(galvoFieldCalService, 'solveFromPhoto').mockResolvedValue(MOCK_SOLVE);
  vi.spyOn(galvoFieldCalService, 'solveFromRuler').mockResolvedValue(MOCK_SOLVE);
  vi.spyOn(galvoFieldCalService, 'exportJczCor').mockResolvedValue('/tmp/lens.cor');
  vi.spyOn(galvoFieldCalService, 'exportBslLensMap').mockResolvedValue('/tmp/lens.json');
  vi.mocked(save).mockReset();
  vi.mocked(open).mockReset();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe('GalvoFieldCalibrationDialog', () => {
  it('exports manual correction offline without claiming measured accuracy', async () => {
    vi.mocked(save).mockResolvedValueOnce('/tmp/manual.json');
    render(<GalvoFieldCalibrationDialog onClose={vi.fn()} />);
    await screen.findByTestId('galvo-field-cal-summary');
    fireEvent.click(screen.getByRole('tab', { name: '2. Measure' }));
    fireEvent.click(screen.getByTestId('galvo-field-cal-mode-manual'));
    const submit = screen.getByTestId('galvo-field-cal-solve-manual') as HTMLButtonElement;
    expect(submit.disabled).toBe(true);
    fireEvent.change(screen.getByTestId('manual-X-bulge'), { target: { value: '2' } });
    expect(submit.disabled).toBe(true);
    fireEvent.change(screen.getByTestId('manual-X-scale'), { target: { value: '-3' } });
    expect(submit.disabled).toBe(false);
    fireEvent.click(submit);
    expect(screen.getByTestId('galvo-field-cal-results').textContent).not.toContain('RMS');
    fireEvent.click(screen.getByTestId('galvo-field-cal-export-bsl'));
    await waitFor(() => expect(galvoFieldCalService.exportBslLensMap).toHaveBeenCalledWith(
      expect.objectContaining({ basis: 'manual', dots: 0, hx: 55, px: [0, 54.45, 0, 0, 0, 0, 0, 0, -1.1, 0] }), expect.anything(), 110, '/tmp/manual.json',
    ));
  });

  it('plans sheet and saves PDF via native dialog', async () => {
    vi.mocked(save).mockResolvedValue('/tmp/sheet.pdf');
    render(<GalvoFieldCalibrationDialog onClose={vi.fn()} initialFieldWidthMm={140} initialFieldHeightMm={140} />);
    await waitFor(() => expect(screen.getByTestId('galvo-field-cal-summary')).toBeTruthy());

    fireEvent.click(screen.getByText('Save Sheet PDF'));
    await waitFor(() => expect(galvoFieldCalService.saveSheetPdf).toHaveBeenCalledWith('a4', '/tmp/sheet.pdf'));
    expect(screen.getByTestId('galvo-field-cal-status')).toBeTruthy();
  });

  it('solves via 6-length manual ruler and exports JCZ .cor and BSL lens map', async () => {
    const onJczCorSaved = vi.fn();
    const onBslLensMapSaved = vi.fn();
    vi.mocked(save)
      .mockResolvedValueOnce('/tmp/lens.cor')
      .mockResolvedValueOnce('/tmp/lens.json');

    render(
      <GalvoFieldCalibrationDialog
        onClose={vi.fn()}
        initialFieldWidthMm={140}
        initialFieldHeightMm={140}
        onJczCorSaved={onJczCorSaved}
        onBslLensMapSaved={onBslLensMapSaved}
      />,
    );
    await waitFor(() => expect(screen.getByTestId('galvo-field-cal-summary')).toBeTruthy());

    fireEvent.click(screen.getByRole('tab', { name: '2. Measure' }));
    fireEvent.click(screen.getByTestId('galvo-field-cal-mode-ruler'));
    fireEvent.click(screen.getByTestId('galvo-field-cal-solve-ruler'));

    await waitFor(() => expect(screen.getByTestId('galvo-field-cal-results')).toBeTruthy());
    expect(screen.getByText(/0\.019 mm RMS/)).toBeTruthy();

    fireEvent.click(screen.getByTestId('galvo-field-cal-export-jcz'));
    await waitFor(() => expect(onJczCorSaved).toHaveBeenCalledWith('/tmp/lens.cor'));

    fireEvent.click(screen.getByTestId('galvo-field-cal-export-bsl'));
    await waitFor(() => expect(onBslLensMapSaved).toHaveBeenCalledWith('/tmp/lens.json'));
  });

  it('analyzes a photo and solves field correction', async () => {
    vi.mocked(open).mockResolvedValue('/tmp/photo.jpg');
    render(<GalvoFieldCalibrationDialog onClose={vi.fn()} initialFieldWidthMm={140} initialFieldHeightMm={140} />);
    await waitFor(() => expect(screen.getByTestId('galvo-field-cal-summary')).toBeTruthy());

    fireEvent.click(screen.getByRole('tab', { name: '2. Measure' }));
    fireEvent.click(screen.getByTestId('galvo-field-cal-choose-photo'));

    await waitFor(() => expect(screen.getByTestId('galvo-field-cal-photo-result')).toBeTruthy());
    fireEvent.click(screen.getByTestId('galvo-field-cal-solve-photo'));

    await waitFor(() => expect(screen.getByTestId('galvo-field-cal-results')).toBeTruthy());
    expect(galvoFieldCalService.solveFromPhoto).toHaveBeenCalledOnce();
  });
});

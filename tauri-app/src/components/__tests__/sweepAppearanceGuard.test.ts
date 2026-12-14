import { describe, expect, it } from 'vitest';
import {
  APPEARANCE_RULES,
  SWEEP_EXTRA_RULES,
  collapseWhitespace,
  findAppearanceViolations,
} from '../../test-utils/appearanceRules';
import unsavedChangesDialog from '../dialogs/UnsavedChangesDialog.tsx?raw';
import deleteDuplicatesDialog from '../dialogs/DeleteDuplicatesDialog.tsx?raw';
import dockDialog from '../dialogs/DockDialog.tsx?raw';
import resizeSlotsDialog from '../dialogs/ResizeSlotsDialog.tsx?raw';
import closeSelectedPathsDialog from '../dialogs/CloseSelectedPathsWithToleranceDialog.tsx?raw';
import artworkBoundsDialog from '../dialogs/ArtworkBoundsDialog.tsx?raw';
import nestDialog from '../dialogs/NestDialog.tsx?raw';
import copyAlongPathDialog from '../dialogs/CopyAlongPathDialog.tsx?raw';
import printDialog from '../dialogs/PrintDialog.tsx?raw';
import barcodeDialog from '../dialogs/BarcodeDialog.tsx?raw';
import textPersonalizationDialog from '../dialogs/TextPersonalizationDialog.tsx?raw';
import booleanAssistantDialog from '../dialogs/BooleanAssistantDialog.tsx?raw';
import pdfPagePickerDialog from '../import/PdfPagePickerDialog.tsx?raw';
import recoveryDialog from '../settings/RecoveryDialog.tsx?raw';
import settingsDialog from '../settings/SettingsDialog.tsx?raw';
import hotkeySettingsPanel from '../settings/HotkeySettingsPanel.tsx?raw';
import hotkeyEditorDialog from '../settings/HotkeyEditorDialog.tsx?raw';
import aboutDialog from '../settings/AboutDialog.tsx?raw';
import updateDialog from '../settings/UpdateDialog.tsx?raw';
import adjustImageDialog from '../dialogs/AdjustImageDialog.tsx?raw';
import traceImageDialog from '../dialogs/TraceImageDialog.tsx?raw';
import machineProfileDialog from '../machine/MachineProfileDialog.tsx?raw';
import preflightDialog from '../machine/PreflightDialog.tsx?raw';
import connectionDiagnosticsPanel from '../panels/ConnectionDiagnosticsPanel.tsx?raw';
import cameraWindow from '../machine/CameraWindow.tsx?raw';
import cameraAlignmentDialog from '../dialogs/CameraAlignmentDialog.tsx?raw';
import cameraCalibrationDialog from '../dialogs/CameraCalibrationDialog.tsx?raw';
import patternPhoto from '../dialogs/PatternPhoto.tsx?raw';
import feedbackReportDialog from '../dialogs/FeedbackReportDialog.tsx?raw';
import feedbackErrorBoundary from '../dialogs/FeedbackErrorBoundary.tsx?raw';
import laserOnboardingDialog from '../dialogs/LaserOnboardingDialog.tsx?raw';
import onboardingScanStep from '../dialogs/onboarding/ScanStep.tsx?raw';
import onboardingFoundStep from '../dialogs/onboarding/FoundStep.tsx?raw';
import onboardingDossierStep from '../dialogs/onboarding/DossierStep.tsx?raw';
import onboardingReviewStep from '../dialogs/onboarding/ReviewStep.tsx?raw';
import onboardingSentStep from '../dialogs/onboarding/SentStep.tsx?raw';
import materialLibrary from '../machine/MaterialLibrary.tsx?raw';
import materialLibraryImportReview from '../machine/MaterialLibraryImportReview.tsx?raw';
import qualityTestShell from '../dialogs/QualityTestShell.tsx?raw';
import materialTestDialog from '../dialogs/MaterialTestDialog.tsx?raw';
import focusTestDialog from '../dialogs/FocusTestDialog.tsx?raw';
import intervalTestDialog from '../dialogs/IntervalTestDialog.tsx?raw';
import testCellPicker from '../dialogs/TestCellPicker.tsx?raw';
import previewWindow from '../dialogs/PreviewWindow.tsx?raw';
import continueJobPreviewBridge from '../dialogs/ContinueJobPreviewBridge.tsx?raw';

/**
 * The stage 4 sweep dialogs keep to the stage 1 appearance rules plus two
 * more: no raw `<button>` and no raw text or number `<input>`. Each task
 * adds the files it converts to FILES (as `?raw` imports) and, only where a
 * Decision keeps a line, its exact trimmed content to ALLOWED with the
 * reason next to it.
 */
const FILES: Record<string, string> = {
  'UnsavedChangesDialog.tsx': unsavedChangesDialog,
  'DeleteDuplicatesDialog.tsx': deleteDuplicatesDialog,
  'DockDialog.tsx': dockDialog,
  'ResizeSlotsDialog.tsx': resizeSlotsDialog,
  'CloseSelectedPathsWithToleranceDialog.tsx': closeSelectedPathsDialog,
  'ArtworkBoundsDialog.tsx': artworkBoundsDialog,
  'NestDialog.tsx': nestDialog,
  'CopyAlongPathDialog.tsx': copyAlongPathDialog,
  'PrintDialog.tsx': printDialog,
  'BarcodeDialog.tsx': barcodeDialog,
  'TextPersonalizationDialog.tsx': textPersonalizationDialog,
  'BooleanAssistantDialog.tsx': booleanAssistantDialog,
  'PdfPagePickerDialog.tsx': pdfPagePickerDialog,
  'RecoveryDialog.tsx': recoveryDialog,
  'SettingsDialog.tsx': settingsDialog,
  'HotkeySettingsPanel.tsx': hotkeySettingsPanel,
  'HotkeyEditorDialog.tsx': hotkeyEditorDialog,
  'AboutDialog.tsx': aboutDialog,
  'UpdateDialog.tsx': updateDialog,
  'AdjustImageDialog.tsx': adjustImageDialog,
  'TraceImageDialog.tsx': traceImageDialog,
  'MachineProfileDialog.tsx': machineProfileDialog,
  'PreflightDialog.tsx': preflightDialog,
  'ConnectionDiagnosticsPanel.tsx': connectionDiagnosticsPanel,
  'CameraWindow.tsx': cameraWindow,
  'CameraAlignmentDialog.tsx': cameraAlignmentDialog,
  'CameraCalibrationDialog.tsx': cameraCalibrationDialog,
  'PatternPhoto.tsx': patternPhoto,
  'FeedbackReportDialog.tsx': feedbackReportDialog,
  'FeedbackErrorBoundary.tsx': feedbackErrorBoundary,
  'LaserOnboardingDialog.tsx': laserOnboardingDialog,
  'ScanStep.tsx': onboardingScanStep,
  'FoundStep.tsx': onboardingFoundStep,
  'DossierStep.tsx': onboardingDossierStep,
  'ReviewStep.tsx': onboardingReviewStep,
  'SentStep.tsx': onboardingSentStep,
  'MaterialLibrary.tsx': materialLibrary,
  'MaterialLibraryImportReview.tsx': materialLibraryImportReview,
  'QualityTestShell.tsx': qualityTestShell,
  'MaterialTestDialog.tsx': materialTestDialog,
  'FocusTestDialog.tsx': focusTestDialog,
  'IntervalTestDialog.tsx': intervalTestDialog,
  'TestCellPicker.tsx': testCellPicker,
  'PreviewWindow.tsx': previewWindow,
  'ContinueJobPreviewBridge.tsx': continueJobPreviewBridge,
};

/** Exact lines (trimmed), or for `title=` the whole attribute with whitespace collapsed. */
const ALLOWED: Record<string, string[]> = {
  // The page field starts empty and is required (the form will not submit
  // without a page); the controlled NumberInput cannot hold an empty value.
  'PdfPagePickerDialog.tsx': ['<input ref={input} type="number" min={1} max={request.pageCount} step={1} required'],
  // The hotkey search keeps the search field pattern of the connected library
  // panels (icon, placeholder, no visible label); TextInput has a visible label
  // and no placeholder.
  'HotkeySettingsPanel.tsx': ["<input aria-label={t('dialog.hotkey_editor.search')}"],
  'CameraAlignmentDialog.tsx': [
    // The camera photo is the click target that places a point (pointer
    // handling kept as it was); a shared Button would pad and size it.
    '<button type="button" onClick={pickImagePoint}',
    // Numbered bed points drawn at their position on the bed diagram.
    '<button key={index} type="button"',
    // The check mark sits on a camera photo, so it is white with a black ring
    // to show on any picture, whatever the theme.
    'className="pointer-events-none absolute h-3 w-3 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white ring-1 ring-black"',
  ],
  // The pattern photo is the click target that places a mark (pointer handling kept as it was).
  'PatternPhoto.tsx': ['<button type="button" className="cursor-crosshair p-0" style={style}'],
  // Width and height start empty and stay empty until both are typed (an
  // empty or partial pair means "not given"); the controlled NumberInput
  // cannot hold an empty value.
  'DossierStep.tsx': [
    '<input type="number" min={1} value={widthText}',
    '<input type="number" min={1} value={heightText}',
  ],
  'MaterialLibrary.tsx': [
    // The one text field of the library (search box and preset editor, each
    // inside Field or with its own aria-label). It keeps the editor's string
    // drafts so Save parses what was typed exactly as before; NumberInput would
    // turn an empty or odd entry into a different saved value.
    'return <input type="text" {...props} className={inputClass} />;',
    // Add on a galvo machine is disabled until the selected layer can seed a
    // preset and explains why through its native title (a disabled control
    // gets no tooltip events).
    "title={features.galvo ? t('marking.seed') : undefined}",
  ],
};

/** Components whose `title` prop is a heading, not a native tooltip. */
const HEADING_TITLE_TAGS = new Set([
  'Section', 'SectionCard', 'PlainSection', 'MovableResizableDialogFrame', 'DialogSection', 'DialogSectionHeader', 'DeviceSection', 'EmptyState',
  'Section', 'SectionCard', 'PlainSection', 'MovableResizableDialogFrame', 'DialogSection', 'DialogSectionHeader', 'EmptyState',
  // The quality-test shell passes its title on to the dialog frame's heading.
  'QualityTestShell',
  // Panel's title is its h3 heading; PreviewWindow passes its title on to the dialog frame's heading.
  'Panel', 'PreviewWindow',
]);

function violations(
  file: string,
  src: string,
  allowed: Record<string, string[]> = ALLOWED,
): string[] {
  return findAppearanceViolations(file, src, allowed[file] ?? [], HEADING_TITLE_TAGS, SWEEP_EXTRA_RULES);
}

/** Allow-list lines that match no violation in their file (or whose file is not scanned). */
function staleAllowances(
  files: Record<string, string>,
  allowed: Record<string, string[]>,
): string[] {
  const stale: string[] = [];
  for (const [file, lines] of Object.entries(allowed)) {
    const src = files[file];
    if (src === undefined) {
      stale.push(`${file}: file is not scanned`);
      continue;
    }
    for (const line of lines) {
      const without = (allowed_: string[]) => findAppearanceViolations(file, src, allowed_, HEADING_TITLE_TAGS, SWEEP_EXTRA_RULES);
      const others = lines.filter((l) => l !== line);
      // The line is live only if removing it from the allow-list adds a violation.
      if (without(others).length === without(lines).length) stale.push(`${file}: ${line}`);
    }
  }
  return stale;
}

describe('Sweep dialogs appearance', () => {
  it('scans every converted file', () => {
    for (const [file, src] of Object.entries(FILES)) expect(src.length, file).toBeGreaterThan(100);
  });

  it('converted files keep to the appearance rules', () => {
    const found = Object.entries(FILES).flatMap(([file, src]) => violations(file, src));
    expect(found).toEqual([]);
  });

  it('every allow-listed line still allows something, so the list cannot go stale', () => {
    expect(staleAllowances(FILES, ALLOWED)).toEqual([]);
  });

  it('catches every shared rule and both sweep rules', () => {
    const sample = [
      '<p className="text-xs">size</p>',
      '<p className="rounded">radius</p>',
      '<p className="uppercase">heading</p>',
      '<p className="bg-red-500">colour</p>',
      '<p className="focus:ring-2">ring</p>',
      '<select value={v}>',
      '<button type="button" onClick={go}>go</button>',
      '<input type="text" value={v} />',
      '<input value={v} />',
      '<input type="number" />',
      '<button title={t("a")}>b</button>',
    ].join('\n');
    const found = violations('sample.tsx', sample);
    for (const rule of [...APPEARANCE_RULES, ...SWEEP_EXTRA_RULES]) {
      expect(found.some((f) => f.includes(` ${rule.name}:`)), rule.name).toBe(true);
    }
    expect(found.some((f) => f.includes('native title on <button>'))).toBe(true);
    expect(found.filter((f) => f.includes('raw text or number input'))).toHaveLength(3);
  });

  it('lets checkboxes, radios, ranges, files, colours and hidden inputs through', () => {
    const sample = ['checkbox', 'radio', 'range', 'file', 'color', 'hidden']
      .map((type) => `<input type="${type}" onChange={go} />`)
      .join('\n');
    expect(violations('sample.tsx', sample)).toEqual([]);
  });

  it('does not report a line on the allow-list', () => {
    const sample = '<button onClick={go}>go</button>';
    expect(violations('sample.tsx', sample)).not.toEqual([]);
    expect(violations('sample.tsx', sample, { 'sample.tsx': [sample] })).toEqual([]);
  });

  it('reports a stale allow-list line', () => {
    const files = { 'sample.tsx': '<Button onClick={go}>go</Button>\n<button onClick={x}>x</button>' };
    expect(staleAllowances(files, { 'sample.tsx': ['<button onClick={x}>x</button>'] })).toEqual([]);
    expect(staleAllowances(files, { 'sample.tsx': ['<button onClick={gone}>x</button>'] })).toEqual([
      'sample.tsx: <button onClick={gone}>x</button>',
    ]);
    expect(staleAllowances(files, { 'other.tsx': ['<button>x</button>'] })).toEqual(['other.tsx: file is not scanned']);
  });

  it('collapses whitespace the way the shared rules do', () => {
    expect(collapseWhitespace('a \n  b')).toBe('a b');
  });
});

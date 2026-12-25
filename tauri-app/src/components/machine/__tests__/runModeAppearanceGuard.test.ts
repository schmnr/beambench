import { describe, expect, it } from 'vitest';
import movePanel from '../MovePanel.tsx?raw';
import laserPanel from '../LaserPanel.tsx?raw';
import jobProgressBar from '../JobProgressBar.tsx?raw';
import overrideControls from '../OverrideControls.tsx?raw';
import statusDisplay from '../StatusDisplay.tsx?raw';
import remoteHostPanel from '../RemoteHostPanel.tsx?raw';
import laserConnectionMode from '../LaserConnectionMode.tsx?raw';
import jogDial from '../JogDial.tsx?raw';
import jobOriginPicker from '../JobOriginPicker.tsx?raw';
import bslBoardPanel from '../BslBoardPanel.tsx?raw';
import bslFocusCard from '../BslFocusCard.tsx?raw';
import bslAutofocus from '../BslAutofocus.tsx?raw';
import bslLensField from '../BslLensField.tsx?raw';
import cylinderCorrectionCard from '../CylinderCorrectionCard.tsx?raw';
import printAndCutBanner from '../PrintAndCutBanner.tsx?raw';
import galvoRotaryQuickControl from '../GalvoRotaryQuickControl.tsx?raw';
import galvoZAxisCard from '../GalvoZAxisCard.tsx?raw';
import bslFramePreview from '../BslFramePreview.tsx?raw';
import bslInputCheck from '../BslInputCheck.tsx?raw';
import bslWorkLight from '../BslWorkLight.tsx?raw';
import bslDoorCheck from '../BslDoorCheck.tsx?raw';
import bslResult from '../BslResult.tsx?raw';
import bslUsbInspection from '../BslUsbInspection.tsx?raw';
import markingSummary from '../MarkingSummary.tsx?raw';
import bslUi from '../bslUi.ts?raw';
import cameraContent from '../CameraContent.tsx?raw';
import cameraOverlayControls from '../CameraOverlayControls.tsx?raw';
import cameraLiveView from '../CameraLiveView.tsx?raw';
import macrosWindow from '../MacrosWindow.tsx?raw';
import consoleWindow from '../ConsoleWindow.tsx?raw';
import deviceSettingsDialog from '../../dialogs/DeviceSettingsDialog.tsx?raw';
import deviceSection from '../DeviceSection.tsx?raw';
import manualSerialConnection from '../ManualSerialConnection.tsx?raw';
import controllerChoiceControls from '../ControllerChoiceControls.tsx?raw';
import galvoConnectionSetup from '../GalvoConnectionSetup.tsx?raw';
import galvoConfigImportReview from '../GalvoConfigImportReview.tsx?raw';
import galvoFirstUseWarning from '../GalvoFirstUseWarning.tsx?raw';
import galvoSourceLimits from '../GalvoSourceLimits.tsx?raw';
import galvoHardwareTuningCard from '../GalvoHardwareTuningCard.tsx?raw';
import galvoLensSlotsCard from '../GalvoLensSlotsCard.tsx?raw';
import galvoRedDotAlignmentWizard from '../GalvoRedDotAlignmentWizard.tsx?raw';
import machinePresetPanel from '../MachinePresetPanel.tsx?raw';
import machineSpeedUnit from '../MachineSpeedUnit.tsx?raw';
import homeOnConnectSetting from '../HomeOnConnectSetting.tsx?raw';
import bslSetup from '../BslSetup.tsx?raw';
import machineStateBanner from '../MachineStateBanner.tsx?raw';
import { collapseWhitespace, findAppearanceViolations } from '../../../test-utils/appearanceRules';

/**
 * Run mode keeps to the stage 1 appearance rules: type tokens, the radius
 * scale, sentence-case headings, theme colours, the one global focus style,
 * the shared Select and app tooltips. A line a Decision keeps is allowed by
 * its exact content (trimmed), with the reason next to it.
 */
const FILES: Record<string, string> = {
  'MovePanel.tsx': movePanel,
  'LaserPanel.tsx': laserPanel,
  'JobProgressBar.tsx': jobProgressBar,
  'OverrideControls.tsx': overrideControls,
  'StatusDisplay.tsx': statusDisplay,
  'RemoteHostPanel.tsx': remoteHostPanel,
  'LaserConnectionMode.tsx': laserConnectionMode,
  'JogDial.tsx': jogDial,
  'JobOriginPicker.tsx': jobOriginPicker,
  'BslBoardPanel.tsx': bslBoardPanel,
  'BslFocusCard.tsx': bslFocusCard,
  'BslAutofocus.tsx': bslAutofocus,
  'BslLensField.tsx': bslLensField,
  'CylinderCorrectionCard.tsx': cylinderCorrectionCard,
  'PrintAndCutBanner.tsx': printAndCutBanner,
  'GalvoRotaryQuickControl.tsx': galvoRotaryQuickControl,
  'GalvoZAxisCard.tsx': galvoZAxisCard,
  'BslFramePreview.tsx': bslFramePreview,
  'BslInputCheck.tsx': bslInputCheck,
  'BslWorkLight.tsx': bslWorkLight,
  'BslDoorCheck.tsx': bslDoorCheck,
  'BslResult.tsx': bslResult,
  'BslUsbInspection.tsx': bslUsbInspection,
  'MarkingSummary.tsx': markingSummary,
  // Only the card styles; the hooks below them carry no classes.
  'bslUi.ts': bslUi.split('export const BslResultsSlot')[0],
  'CameraContent.tsx': cameraContent,
  'CameraOverlayControls.tsx': cameraOverlayControls,
  'CameraLiveView.tsx': cameraLiveView,
  'MacrosWindow.tsx': macrosWindow,
  'ConsoleWindow.tsx': consoleWindow,
  // The Devices dialog and the parts its tabs render.
  'DeviceSettingsDialog.tsx': deviceSettingsDialog,
  'DeviceSection.tsx': deviceSection,
  'ManualSerialConnection.tsx': manualSerialConnection,
  'ControllerChoiceControls.tsx': controllerChoiceControls,
  'GalvoConnectionSetup.tsx': galvoConnectionSetup,
  'GalvoConfigImportReview.tsx': galvoConfigImportReview,
  'GalvoFirstUseWarning.tsx': galvoFirstUseWarning,
  'GalvoSourceLimits.tsx': galvoSourceLimits,
  'GalvoHardwareTuningCard.tsx': galvoHardwareTuningCard,
  'GalvoLensSlotsCard.tsx': galvoLensSlotsCard,
  'GalvoRedDotAlignmentWizard.tsx': galvoRedDotAlignmentWizard,
  'MachinePresetPanel.tsx': machinePresetPanel,
  'MachineSpeedUnit.tsx': machineSpeedUnit,
  'HomeOnConnectSetting.tsx': homeOnConnectSetting,
  'BslSetup.tsx': bslSetup,
  'MachineStateBanner.tsx': machineStateBanner,
};

/** Exact lines (trimmed), or for `title=` the whole attribute with whitespace collapsed. */
const ALLOWED: Record<string, string[]> = {
  // A disabled button gets no hover or focus, so its help falls back to the native title.
  'MovePanel.tsx': ["title={machineZeroReady ? undefined : t('panels.move.return_homed_xy_help')}"],
  // Frame is disabled until User Origin is set; the disabled control keeps its native title.
  'LaserPanel.tsx': ["title={ positioningReady ? undefined : t('panels.machine.laser.user_origin_required_title') }"],
};

/** Components whose `title` prop is a heading, not a native tooltip. */
const HEADING_TITLE_TAGS = new Set([
  'Section', 'SectionCard', 'PlainSection', 'GalvoCard', 'BslResult', 'MachineStateBanner',
  'MovableResizableDialogFrame', 'PreviewWindow', 'DialogSectionHeader', 'EmptyState',
  'DeviceSection',
]);

const collapse = collapseWhitespace;

function violations(file: string, src: string): string[] {
  return findAppearanceViolations(file, src, ALLOWED[file] ?? [], HEADING_TITLE_TAGS);
}

describe('Run mode appearance', () => {
  it('scans every Run mode file', () => {
    for (const [file, src] of Object.entries(FILES)) expect(src.length, file).toBeGreaterThan(100);
  });

  it('Run mode files keep to the appearance rules', () => {
    const found = Object.entries(FILES).flatMap(([file, src]) => violations(file, src));
    expect(found).toEqual([]);
  });

  it('every allow-listed line still exists, so the list cannot go stale', () => {
    for (const [file, lines] of Object.entries(ALLOWED)) {
      const source = collapse(FILES[file]);
      for (const line of lines) expect(source.includes(line), `${file}: ${line}`).toBe(true);
    }
  });

  it('the guard catches what it is meant to catch', () => {
    const sample = [
      '<p className="text-xs rounded uppercase bg-red-500 focus:ring-2">x</p>',
      '<p className="rounded-t-md">side</p>',
      '<p className="rounded-l">side default</p>',
      '<p className="rounded-tl-lg">corner</p>',
      '<p className="rounded-bb-control rounded-t-bb-panel rounded-full rounded-none rounded-[5px] rounded-l-full">ok</p>',
      '<select value={v}>',
      '<button title={t("a")}>b</button>',
      '<Section title={t("heading")}>c</Section>',
    ].join('\n');
    const found = violations('sample.tsx', sample);
    for (const name of ['hand-set text size', 'default radius', 'uppercase heading', 'raw colour class', 'per-control focus ring', 'raw select']) {
      expect(found.some((f) => f.includes(name)), name).toBe(true);
    }
    expect(found.some((f) => f.includes('native title on <button>'))).toBe(true);
    expect(found.some((f) => f.includes('<Section>'))).toBe(false);
    for (const side of ['rounded-t-md', 'rounded-l"', 'rounded-tl-lg']) {
      expect(found.some((f) => f.includes('default radius') && f.includes(side)), side).toBe(true);
    }
    expect(found.some((f) => f.includes('default radius') && f.includes('>ok<'))).toBe(false);
  });
});

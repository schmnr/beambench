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
import g3BoardPanel from '../G3BoardPanel.tsx?raw';
import g3FocusCard from '../G3FocusCard.tsx?raw';
import g3Autofocus from '../G3Autofocus.tsx?raw';
import g3LensField from '../G3LensField.tsx?raw';
import g3FramePreview from '../G3FramePreview.tsx?raw';
import g3InputCheck from '../G3InputCheck.tsx?raw';
import g3WorkLight from '../G3WorkLight.tsx?raw';
import g3DoorCheck from '../G3DoorCheck.tsx?raw';
import g3Result from '../G3Result.tsx?raw';
import bslUsbInspection from '../BslUsbInspection.tsx?raw';
import markingSummary from '../MarkingSummary.tsx?raw';
import g3Ui from '../g3Ui.ts?raw';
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
import galvoFirstUseWarning from '../GalvoFirstUseWarning.tsx?raw';
import galvoSourceLimits from '../GalvoSourceLimits.tsx?raw';
import machinePresetPanel from '../MachinePresetPanel.tsx?raw';
import machineSpeedUnit from '../MachineSpeedUnit.tsx?raw';
import homeOnConnectSetting from '../HomeOnConnectSetting.tsx?raw';
import g3Setup from '../G3Setup.tsx?raw';
import machineStateBanner from '../MachineStateBanner.tsx?raw';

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
  'G3BoardPanel.tsx': g3BoardPanel,
  'G3FocusCard.tsx': g3FocusCard,
  'G3Autofocus.tsx': g3Autofocus,
  'G3LensField.tsx': g3LensField,
  'G3FramePreview.tsx': g3FramePreview,
  'G3InputCheck.tsx': g3InputCheck,
  'G3WorkLight.tsx': g3WorkLight,
  'G3DoorCheck.tsx': g3DoorCheck,
  'G3Result.tsx': g3Result,
  'BslUsbInspection.tsx': bslUsbInspection,
  'MarkingSummary.tsx': markingSummary,
  // Only the card styles; the hooks below them carry no classes.
  'g3Ui.ts': g3Ui.split('export const G3ResultsSlot')[0],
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
  'GalvoFirstUseWarning.tsx': galvoFirstUseWarning,
  'GalvoSourceLimits.tsx': galvoSourceLimits,
  'MachinePresetPanel.tsx': machinePresetPanel,
  'MachineSpeedUnit.tsx': machineSpeedUnit,
  'HomeOnConnectSetting.tsx': homeOnConnectSetting,
  'G3Setup.tsx': g3Setup,
  'MachineStateBanner.tsx': machineStateBanner,
};

/** Exact lines (trimmed), or for `title=` the whole attribute with whitespace collapsed. */
const ALLOWED: Record<string, string[]> = {
  // A disabled button gets no hover or focus, so its help falls back to the native title.
  'MovePanel.tsx': ["title={machineZeroReady ? undefined : t('panels.move.return_homed_xy_help')}"],
  // Frame is disabled until User Origin is set; the disabled control keeps its native title.
  'LaserPanel.tsx': ["title={ positioningReady ? undefined : t('panels.machine.laser.user_origin_required_title') }"],
  // Only set while the button is disabled (no saved focus position); it explains itself through it.
  'G3Autofocus.tsx': ["title={saved(source.id) ? undefined : t('panels.machine.camera.focus_none_saved')}"],
};

const RULES: { name: string; pattern: RegExp }[] = [
  { name: 'hand-set text size', pattern: /\btext-(xxs|xs|sm|base|lg|[2-9]?xl)\b|\btext-\[\d+(\.\d+)?px\]/ },
  // Only the radius scale passes: rounded-bb-*, rounded-full, rounded-none (and an explicit rounded-[Npx]),
  // on any side or corner (rounded-t-bb-control); default and Tailwind sizes fail (rounded, rounded-t-md, rounded-tl-lg).
  {
    name: 'default radius',
    pattern: /\brounded(-(t|r|b|l|tl|tr|br|bl|s|e|ss|se|es|ee))?(-(sm|md|lg|xl|2xl|3xl))?(?![-\w[])/,
  },
  { name: 'uppercase heading', pattern: /\buppercase\b|tracking-wider|tracking-\[0\./ },
  {
    name: 'raw colour class',
    pattern:
      /\b(bg|text|border|from|via|to|ring|accent|fill|stroke|outline|divide|shadow)-(slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose)-\d{2,3}\b|\b(bg|text|border)-(white|black)\b|gradient/,
  },
  { name: 'per-control focus ring', pattern: /focus(-visible)?:ring/ },
  { name: 'raw select', pattern: /<select\b/ },
];

/** Components whose `title` prop is a heading, not a native tooltip. */
const HEADING_TITLE_TAGS = new Set([
  'Section', 'SectionCard', 'PlainSection', 'GalvoCard', 'G3Result', 'MachineStateBanner',
  'MovableResizableDialogFrame', 'PreviewWindow', 'DialogSectionHeader', 'EmptyState',
  'DeviceSection',
]);

/** The tag whose attributes contain `index`, found by walking back over balanced braces. */
function enclosingTag(src: string, index: number): string | null {
  let depth = 0;
  for (let i = index - 1; i >= 0; i -= 1) {
    const c = src[i];
    if (c === '}') depth += 1;
    else if (c === '{') depth -= 1;
    else if (depth === 0 && c === '<') {
      const match = /^<([A-Za-z][\w.]*)/.exec(src.slice(i));
      if (match) return match[1];
    }
    if (depth < 0) return null;
  }
  return null;
}

const collapse = (text: string) => text.replace(/\s+/g, ' ').trim();

/** The whole `title=...` attribute at `index`, across lines, with whitespace collapsed. */
function attributeAt(src: string, index: number): string {
  const valueStart = index + 'title='.length;
  let end = valueStart + 1;
  if (src[valueStart] === '{') {
    for (let depth = 0, i = valueStart; i < src.length; i += 1) {
      if (src[i] === '{') depth += 1;
      else if (src[i] === '}' && --depth === 0) { end = i + 1; break; }
    }
  } else {
    end = src.indexOf(src[valueStart], valueStart + 1) + 1;
  }
  return collapse(src.slice(index, end));
}

function violations(file: string, src: string): string[] {
  const allowed = new Set(ALLOWED[file] ?? []);
  const found: string[] = [];
  src.split('\n').forEach((raw, i) => {
    const line = raw.trim();
    if (allowed.has(line) || line.startsWith('//') || line.startsWith('*')) return;
    for (const rule of RULES) {
      if (rule.pattern.test(line)) found.push(`${file}:${i + 1} ${rule.name}: ${line}`);
    }
  });
  for (const match of src.matchAll(/\btitle=/g)) {
    const tag = enclosingTag(src, match.index);
    if (tag === null || HEADING_TITLE_TAGS.has(tag)) continue;
    const attribute = attributeAt(src, match.index);
    if (allowed.has(attribute)) continue;
    found.push(`${file} native title on <${tag}>: ${attribute}`);
  }
  return found;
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

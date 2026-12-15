import { describe, expect, it } from 'vitest';
import { collapseWhitespace, findAppearanceViolations } from '../../../test-utils/appearanceRules';
import panelColumn from '../PanelColumn.tsx?raw';
import bottomPanel from '../BottomPanel.tsx?raw';
import floatingPanel from '../FloatingPanel.tsx?raw';
import floatingPanelLayer from '../FloatingPanelLayer.tsx?raw';
import zoneSplitter from '../ZoneSplitter.tsx?raw';
import panelResizer from '../PanelResizer.tsx?raw';
import appShell from '../AppShell.tsx?raw';
import tabBar from '../../shared/TabBar.tsx?raw';
import contextMenu from '../../shared/ContextMenu.tsx?raw';
import creationToolbar from '../CreationToolbar.tsx?raw';
import modifiersToolbar from '../ModifiersToolbar.tsx?raw';
import toolbarSubmenuButton from '../../shared/ToolbarSubmenuButton.tsx?raw';
import iconButton from '../../shared/IconButton.tsx?raw';
import outlinerPanel from '../../panels/OutlinerPanel.tsx?raw';
import iconToggleButton from '../../shared/IconToggleButton.tsx?raw';
import selectionIsolationBreadcrumb from '../../canvas/SelectionIsolationBreadcrumb.tsx?raw';
import selectionPickerPopover from '../../canvas/SelectionPickerPopover.tsx?raw';
import textEditOverlay from '../../canvas/TextEditOverlay.tsx?raw';
import importDropZone from '../../import/ImportDropZone.tsx?raw';
import layerList from '../../layers/LayerList.tsx?raw';
import panelComponents from '../../../panels/panelComponents.tsx?raw';
import subLayerStack from '../../properties/SubLayerStack.tsx?raw';
import galvoEntryControls from '../../properties/GalvoEntryControls.tsx?raw';
import galvoCutFields from '../../properties/GalvoCutFields.tsx?raw';
import galvoTimingFields from '../../properties/GalvoTimingFields.tsx?raw';
import depthMapFields from '../../properties/DepthMapFields.tsx?raw';
import fillAngles from '../../properties/FillAngles.tsx?raw';
import rasterPropertiesPanel from '../../properties/RasterPropertiesPanel.tsx?raw';
import cutSettingsEditor from '../../layers/CutSettingsEditor.tsx?raw';
import layerTabs from '../../layers/LayerTabs.tsx?raw';
import propertiesPanel from '../../properties/PropertiesPanel.tsx?raw';
import selectionLayerControl from '../../properties/SelectionLayerControl.tsx?raw';
import selectionArrangeSection from '../../properties/SelectionArrangeSection.tsx?raw';
import transformSection from '../../properties/TransformSection.tsx?raw';
import ninePointPicker from '../../shared/NinePointPicker.tsx?raw';
import textPropertiesPanel from '../../properties/TextPropertiesPanel.tsx?raw';
import textControls from '../../properties/TextControls.tsx?raw';
import fontPicker from '../../properties/FontPicker.tsx?raw';
import textDefaultsSection from '../../properties/TextDefaultsSection.tsx?raw';
import segmentedControl from '../../shared/SegmentedControl.tsx?raw';
import contextualToolSection from '../../properties/ContextualToolSection.tsx?raw';
import nodeEditingSection from '../../properties/NodeEditingSection.tsx?raw';
import measurementPropertiesSection from '../../properties/MeasurementPropertiesSection.tsx?raw';
import tabPropertiesSection from '../../properties/TabPropertiesSection.tsx?raw';
import warpPropertiesSection from '../../properties/WarpPropertiesSection.tsx?raw';
import radiusPropertiesSection from '../../properties/RadiusPropertiesSection.tsx?raw';
import modifierPropertiesSection from '../../properties/ModifierPropertiesSection.tsx?raw';
import offsetPropertiesSection from '../../properties/OffsetPropertiesSection.tsx?raw';
import gridArrayPropertiesSection from '../../properties/GridArrayPropertiesSection.tsx?raw';
import circularArrayPropertiesSection from '../../properties/CircularArrayPropertiesSection.tsx?raw';
import panelParts from '../../shared/Panel.tsx?raw';
import libraryDrawer from '../LibraryDrawer.tsx?raw';
import artLibraryPanel from '../../panels/ArtLibraryPanel.tsx?raw';
import craftgineerPanel from '../../panels/CraftgineerPanel.tsx?raw';
import projectNotesPanel from '../../panels/ProjectNotesPanel.tsx?raw';
import welcomeDialog from '../../welcome/WelcomeDialog.tsx?raw';

/**
 * Design mode keeps to the stage 1 appearance rules: type tokens, the radius
 * scale, sentence-case headings, theme colours, the one global focus style,
 * the shared Select and app tooltips. Each stage 3 task adds the files it
 * converts here (imported with `?raw`). A line a Decision keeps is allowed by
 * its exact content (trimmed), with the reason next to it.
 */
const FILES: Record<string, string> = {
  // Task 2: dock chrome
  'PanelColumn.tsx': panelColumn,
  'BottomPanel.tsx': bottomPanel,
  'FloatingPanel.tsx': floatingPanel,
  'FloatingPanelLayer.tsx': floatingPanelLayer,
  'ZoneSplitter.tsx': zoneSplitter,
  'PanelResizer.tsx': panelResizer,
  'AppShell.tsx': appShell,
  'TabBar.tsx': tabBar,
  // Task 3: the shared context menu
  'ContextMenu.tsx': contextMenu,
  // Task 4: the tool rail, the modifiers rail, the shape flyout and the rail button
  'CreationToolbar.tsx': creationToolbar,
  'ModifiersToolbar.tsx': modifiersToolbar,
  'ToolbarSubmenuButton.tsx': toolbarSubmenuButton,
  'IconButton.tsx': iconButton,
  // Task 12: the Outliner, its row toggles and the canvas overlays
  'OutlinerPanel.tsx': outlinerPanel,
  'IconToggleButton.tsx': iconToggleButton,
  'SelectionIsolationBreadcrumb.tsx': selectionIsolationBreadcrumb,
  'SelectionPickerPopover.tsx': selectionPickerPopover,
  'TextEditOverlay.tsx': textEditOverlay,
  'ImportDropZone.tsx': importDropZone,
  // Task 5: the layer card (title row, switches, colour picker, empty states)
  'LayerList.tsx': layerList,
  'panelComponents.tsx': panelComponents,
  // Task 6 and 7: the sub-layer stack, its mode blocks, the Cut Settings dialog, the layer tabs
  // and the image object panel
  'SubLayerStack.tsx': subLayerStack,
  'GalvoEntryControls.tsx': galvoEntryControls,
  'GalvoCutFields.tsx': galvoCutFields,
  'GalvoTimingFields.tsx': galvoTimingFields,
  'DepthMapFields.tsx': depthMapFields,
  'FillAngles.tsx': fillAngles,
  'RasterPropertiesPanel.tsx': rasterPropertiesPanel,
  'CutSettingsEditor.tsx': cutSettingsEditor,
  'LayerTabs.tsx': layerTabs,
  // Task 8: the Properties panel shell, layer assignment and Arrange (Transform, Text,
  // tool and modifier sections are Tasks 9 to 11, in their own files)
  'PropertiesPanel.tsx': propertiesPanel,
  'SelectionLayerControl.tsx': selectionLayerControl,
  'SelectionArrangeSection.tsx': selectionArrangeSection,
  // Task 9: the Transform section and the shared nine-point picker it shares with Job Origin
  'TransformSection.tsx': transformSection,
  'NinePointPicker.tsx': ninePointPicker,
  // Task 10: the text object panel, the shared text controls, the font picker and the
  // text tool defaults, and the shared segmented control they now use
  'TextPropertiesPanel.tsx': textPropertiesPanel,
  'TextControls.tsx': textControls,
  'FontPicker.tsx': fontPicker,
  'TextDefaultsSection.tsx': textDefaultsSection,
  'SegmentedControl.tsx': segmentedControl,
  // Task 11: the tool and modifier sections and the shared Section they collapse through
  'ContextualToolSection.tsx': contextualToolSection,
  'NodeEditingSection.tsx': nodeEditingSection,
  'MeasurementPropertiesSection.tsx': measurementPropertiesSection,
  'TabPropertiesSection.tsx': tabPropertiesSection,
  'WarpPropertiesSection.tsx': warpPropertiesSection,
  'RadiusPropertiesSection.tsx': radiusPropertiesSection,
  'ModifierPropertiesSection.tsx': modifierPropertiesSection,
  'OffsetPropertiesSection.tsx': offsetPropertiesSection,
  'GridArrayPropertiesSection.tsx': gridArrayPropertiesSection,
  'CircularArrayPropertiesSection.tsx': circularArrayPropertiesSection,
  'Panel.tsx': panelParts,
  // Library drawer and libraries (Task 13).
  'LibraryDrawer.tsx': libraryDrawer,
  'ArtLibraryPanel.tsx': artLibraryPanel,
  'CraftgineerPanel.tsx': craftgineerPanel,
  'ProjectNotesPanel.tsx': projectNotesPanel,
  // Startup screen (Task 15). Its stylesheet is not scanned: a test in welcomeDialog.test.tsx
  // keeps hard-coded colours out of the frame part of WelcomeDialog.css.
  'WelcomeDialog.tsx': welcomeDialog,
};

/** Exact lines (trimmed), or for `title=` the whole attribute with whitespace collapsed. */
const ALLOWED: Record<string, string[]> = {
  'IconButton.tsx': [
    // A disabled button gets no mouse events, so the shared Tooltip cannot show on
    // hover; the native title is how a disabled rail modifier names itself.
    'title={disabled ? label : undefined}',
  ],
  'SubLayerStack.tsx': [
    // Add sub-layer is disabled at 11 entries; a disabled button gets no mouse events, so
    // the shared Tooltip cannot show and the native title says why (both layouts).
    'title={maxTitle}',
    // The three Offset Fill placeholders (two checkboxes and a number box) are always
    // disabled; the wrapper's native title explains why, as a disabled control cannot
    // show the shared Tooltip.
    'title={offsetFillUnsupportedHelp}',
  ],
  'ArtLibraryPanel.tsx': [
    // The thumbnail's paper: artwork is drawn on white in both themes, like the canvas bed
    // (allow-listed in themeTokens.test.ts).
    'className="flex items-center justify-center overflow-hidden rounded-bb-control bg-white shadow-[inset_0_0_0_1px_rgb(var(--bb-border))]"',
  ],
  'CraftgineerPanel.tsx': [
    // A connected library preview on white paper in both themes (allow-listed in themeTokens.test.ts).
    'className="flex h-28 items-center justify-center overflow-hidden rounded-bb-control bg-white"',
  ],
  'TextControls.tsx': [
    // The i18n key of the Uppercase toggle, not a text-transform class.
    "label={t('panels.text_properties.uppercase')}",
  ],
};

/** Components whose `title` prop is a heading, not a native tooltip. */
const HEADING_TITLE_TAGS = new Set([
  'Section', 'SectionCard', 'PlainSection', 'GalvoCard', 'BslResult', 'MachineStateBanner',
  'MovableResizableDialogFrame', 'PreviewWindow', 'DialogSectionHeader', 'EmptyState',
  'DeviceSection',
  // The floating panel's title bar heading (Task 2).
  'FloatingPanel',
  // The heading of a cut settings mode block and of the galvo source group (Task 7).
  'ModeBlock', 'GalvoEntryControls',
  // The heading of a text block inside the text card (Task 10).
  'InspectorGroup',
  // The heading of a tool or modifier section (Task 11).
  'ContextualToolSection',
  // The Art Library's rename and delete prompt (Task 13).
  'ArtLibraryDialog',
]);

function violations(file: string, src: string): string[] {
  return findAppearanceViolations(file, src, ALLOWED[file] ?? [], HEADING_TITLE_TAGS);
}

describe('Design mode appearance', () => {
  it('scans every Design mode file', () => {
    for (const [file, src] of Object.entries(FILES)) expect(src.length, file).toBeGreaterThan(100);
  });

  it('Design mode files keep to the appearance rules', () => {
    const found = Object.entries(FILES).flatMap(([file, src]) => violations(file, src));
    expect(found).toEqual([]);
  });

  it('every allow-listed line still exists, so the list cannot go stale', () => {
    for (const [file, lines] of Object.entries(ALLOWED)) {
      expect(FILES[file], `${file} is allow-listed but not scanned`).toBeDefined();
      const source = collapseWhitespace(FILES[file]);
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

  it('an allow-listed line is skipped, and a line that is not stays flagged', () => {
    const src = '<p className="text-xs">kept</p>\n<p className="text-sm">new</p>';
    const found = findAppearanceViolations('sample.tsx', src, ['<p className="text-xs">kept</p>'], HEADING_TITLE_TAGS);
    expect(found).toHaveLength(1);
    expect(found[0]).toContain('text-sm');
  });
});

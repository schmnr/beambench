import { describe, expect, it } from 'vitest';
import {
  APPEARANCE_RULES,
  SWEEP_EXTRA_RULES,
  collapseWhitespace,
  findAppearanceViolations,
} from '../../test-utils/appearanceRules';
/**
 * Every component under `components/` keeps to the stage 1 appearance rules
 * plus two more: no raw `<button>` and no raw text or number `<input>`. The
 * guard reads the whole folder, so a new or forgotten file cannot slip past
 * it. Tests, icons and the shared parts that legitimately render the raw
 * element (SHARED_RAW_PARTS, held to their own rules in
 * shared/__tests__/appearanceGuard.test.ts) are not scanned.
 * A line a Decision keeps goes into ALLOWED by its exact trimmed content, or
 * for `title=` the whole attribute with whitespace collapsed, with the reason
 * next to it.
 */
const SOURCES = import.meta.glob<string>('../**/*.tsx', { query: '?raw', import: 'default', eager: true });

/** Shared parts that are the one place a raw button, input or native title is built. */
const SHARED_RAW_PARTS = new Set([
  'Button', 'IconButton', 'IconToggleButton', 'ToggleSwitch', 'Toggle', 'Select', 'SegmentedControl',
  'TabBar', 'Panel', 'NumberStepper', 'NumberInput', 'TextInput', 'TextArea', 'RangeInput',
  'NinePointPicker', 'ContextMenu', 'ToolbarSubmenuButton', 'DialogPrimitives',
  'MovableResizableDialogFrame', 'Tooltip',
].map((name) => `${name}.tsx`));

const baseName = (path: string) => path.slice(path.lastIndexOf('/') + 1);

/** The scanned files of a glob map, keyed by file name (unique across the folder). */
function scannedFiles(sources: Record<string, string>): Record<string, string> {
  const files: Record<string, string> = {};
  for (const [path, src] of Object.entries(sources)) {
    const name = baseName(path);
    if (path.includes('/__tests__/') || path.endsWith('.test.tsx') || path.startsWith('../icons/')) continue;
    if (path.startsWith('../shared/') && SHARED_RAW_PARTS.has(name)) continue;
    if (name in files) throw new Error(`two scanned files are called ${name}`);
    files[name] = src;
  }
  return files;
}

const FILES = scannedFiles(SOURCES);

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
  // From the Run mode guard: a disabled button gets no hover or focus, so its help falls back to the native title.
  'MovePanel.tsx': ["title={machineZeroReady ? undefined : t('panels.move.return_homed_xy_help')}"],
  // From the Run mode guard: Frame is disabled until User Origin is set; the disabled control keeps its native title.
  'LaserPanel.tsx': ["title={ positioningReady ? undefined : t('panels.machine.laser.user_origin_required_title') }"],
  // From the Run mode guard: only set while the button is disabled (no saved focus position); it explains itself through it.
  'G3Autofocus.tsx': ["title={saved(source.id) ? undefined : t('panels.machine.camera.focus_none_saved')}"],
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
  'Section', 'SectionCard', 'PlainSection', 'MovableResizableDialogFrame', 'DialogSection', 'DialogSectionHeader',
  'DeviceSection', 'EmptyState', 'GalvoCard', 'G3Result', 'MachineStateBanner',
  // The quality-test shell passes its title on to the dialog frame's heading.
  'QualityTestShell',
  // Panel's title is its h3 heading; PreviewWindow passes its title on to the dialog frame's heading.
  'Panel', 'PreviewWindow',
  // The floating panel's title bar heading.
  'FloatingPanel',
  // The heading of a cut settings mode block and of the galvo source group.
  'ModeBlock', 'GalvoEntryControls',
  // The heading of a text block inside the text card.
  'InspectorGroup',
  // The heading of a tool or modifier section.
  'ContextualToolSection',
  // The Art Library's rename and delete prompt.
  'ArtLibraryDialog',
]);

/**
 * TEMPORARY (Task 12): what the whole-folder guard still reports, without line
 * numbers, after the conversions that a shared part fits. More than a third of
 * what it first reported would have to be allow-listed, so these wait for a
 * ruling on the rule (see the task report) before they move to ALLOWED or the
 * rule changes. The list must be empty before the stage is done.
 */
const TO_DO: string[] = [
  "SelectionPickerPopover.tsx raw button: <button",
  "DeviceSettingsDialog.tsx raw text or number input: <input",
  "DeviceSettingsDialog.tsx raw button: <button",
  "LayerList.tsx raw button: <button",
  "LayerTabs.tsx raw button: <button",
  "LayerTabs.tsx raw text or number input: <input",
  "AppShell.tsx raw button: <button",
  "LibraryDrawer.tsx raw button: <button",
  "MainToolbar.tsx hand-set text size: <span className=\"absolute -bottom-1 -right-1 flex h-3.5 min-w-3.5 items-center justify-center rounded-full border border-bb-panel bg-bb-accent px-0.5 text-[9px] font-bold leading-none text-bb-on-accent tabular-nums\">",
  "MainToolbar.tsx raw button: <button",
  "MainToolbar.tsx raw colour class: <div className=\"h-full w-[30%] animate-bb-sweep bg-gradient-to-r from-transparent via-bb-accent to-transparent\" />",
  "MenuBar.tsx raw button: <button className={menuTriggerClass(open)} onClick={onToggle}>",
  "MenuBar.tsx raw button: <button ref={buttonRef} type=\"button\" aria-haspopup=\"menu\" aria-expanded={open}",
  "MenuBar.tsx raw button: <button className={menuItemClass(disabled)} onClick={disabled ? undefined : onClick} disabled={disabled}>",
  "PanelColumn.tsx raw button: <button",
  "StatusBar.tsx raw button: <button",
  "G3BoardPanel.tsx raw button: <button type=\"button\" aria-expanded={open} onClick={toggle}",
  "G3WorkLight.tsx raw button: {levels.map(level => <button key={level} type=\"button\" aria-pressed={light === level}",
  "JogDial.tsx raw button: <button",
  "MovePanel.tsx raw button: <button",
  "RemoteHostPanel.tsx raw button: <button",
  "ArtLibraryPanel.tsx raw button: <button",
  "ArtLibraryPanel.tsx raw text or number input: <input",
  "CraftgineerPanel.tsx raw text or number input: <input",
  "OutlinerPanel.tsx raw text or number input: <input",
  "OutlinerPanel.tsx raw button: <button",
  "DepthMapFields.tsx raw text or number input: <input",
  "FontPicker.tsx raw text or number input: <input",
  "FontPicker.tsx raw button: <button",
  "GalvoCutFields.tsx raw text or number input: <input",
  "SubLayerStack.tsx raw button: <button",
  "WelcomeDialog.tsx raw button: <button",
];

function violations(
  file: string,
  src: string,
  allowed: Record<string, string[]> = ALLOWED,
): string[] {
  return findAppearanceViolations(file, src, allowed[file] ?? [], HEADING_TITLE_TAGS, SWEEP_EXTRA_RULES);
}

const withoutLineNumber = (finding: string) => finding.replace(/^([^:\s]+):\d+ /, '$1 ');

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
      const without = (allowed_: string[]) => violations(file, src, { [file]: allowed_ });
      const others = lines.filter((l) => l !== line);
      // The line is live only if removing it from the allow-list adds a violation.
      if (without(others).length === without(lines).length) stale.push(`${file}: ${line}`);
    }
  }
  return stale;
}

describe('Components appearance (whole folder)', () => {
  it('scans every component file under components/', () => {
    expect(Object.keys(FILES).length).toBeGreaterThan(120);
    for (const [file, src] of Object.entries(FILES)) expect(src.length, file).toBeGreaterThan(100);
    for (const name of ['MenuBar.tsx', 'DeviceSettingsDialog.tsx', 'WelcomeDialog.tsx', 'Toast.tsx']) {
      expect(FILES[name], name).toBeDefined();
    }
  });

  it('skips tests, icons and the shared parts that build the raw element', () => {
    const files = scannedFiles({
      '../layout/Kept.tsx': 'a',
      '../layout/__tests__/Helper.tsx': 'b',
      '../layout/Thing.test.tsx': 'c',
      '../icons/Glyph.tsx': 'd',
      '../shared/Button.tsx': 'e',
      '../shared/Toast.tsx': 'f',
    });
    expect(Object.keys(files)).toEqual(['Kept.tsx', 'Toast.tsx']);
  });

  it('checks a file added anywhere under components/', () => {
    const files = scannedFiles({ ...SOURCES, '../somewhere/NewPanel.tsx': '<button onClick={go}>go</button>' });
    expect(violations('NewPanel.tsx', files['NewPanel.tsx'])).toEqual([
      'NewPanel.tsx:1 raw button: <button onClick={go}>go</button>',
    ]);
  });

  it('every component keeps to the appearance rules', () => {
    const found = Object.entries(FILES)
      .flatMap(([file, src]) => violations(file, src))
      .filter((finding) => !TO_DO.includes(withoutLineNumber(finding)));
    expect(found).toEqual([]);
  });

  it('every entry still on the to-do list is still reported, so the list only shrinks', () => {
    const found = new Set(Object.entries(FILES).flatMap(([file, src]) => violations(file, src)).map(withoutLineNumber));
    expect(TO_DO.filter((entry) => !found.has(entry))).toEqual([]);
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

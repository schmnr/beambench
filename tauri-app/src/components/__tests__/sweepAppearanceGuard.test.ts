import { describe, expect, it } from 'vitest';
import {
  APPEARANCE_RULES,
  SWEEP_EXTRA_RULES,
  collapseWhitespace,
  findAppearanceViolations,
} from '../../test-utils/appearanceRules';
/**
 * Allow-list entries match exact source lines, so reformatting an allowed
 * file means updating its entries here.
 *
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
  // The draft profile's work area keeps the same string drafts and native
  // required/min/max checks its form submit relies on.
  'DraftStep.tsx': [
    '<input type="number" value={width} onChange={(e) => setWidth(e.target.value)}',
    '<input type="number" value={height} onChange={(e) => setHeight(e.target.value)}',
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
  'MovePanel.tsx': [
    // From the Run mode guard: a disabled button gets no hover or focus, so its help falls back to the native title.
    "title={machineZeroReady ? undefined : t('panels.move.return_homed_xy_help')}",
    // A stop control keeps the solid stop colour.
    '<button data-testid="stop-jog-button"',
    // The Saved positions disclosure (caret, count, aria-expanded); no shared disclosure part.
    '<button onClick={() => setSavedOpen(!savedOpen)}',
  ],
  // From the Run mode guard: Frame is disabled until User Origin is set; the disabled control keeps its native title.
  'LaserPanel.tsx': ["title={ positioningReady ? undefined : t('panels.machine.laser.user_origin_required_title') }"],
  // From the Run mode guard: only set while the button is disabled (no saved focus position); it explains itself through it.
  'BslAutofocus.tsx': ["title={saved(source.id) ? undefined : t('panels.machine.camera.focus_none_saved')}"],
  'SubLayerStack.tsx': [
    // Add sub-layer is disabled at 11 entries; a disabled button gets no mouse events, so
    // the shared Tooltip cannot show and the native title says why (both layouts).
    'title={maxTitle}',
    // The three Offset Fill placeholders (two checkboxes and a number box) are always
    // disabled; the wrapper's native title explains why, as a disabled control cannot
    // show the shared Tooltip.
    'title={offsetFillUnsupportedHelp}',
    // Sub-layer tabs with roving tab index and refs; the wide dock's dashed add tile is laid out by index.css.
    '<button key={entry.id}',
    '<button type="button"',
  ],
  'ArtLibraryPanel.tsx': [
    // The thumbnail's paper: artwork is drawn on white in both themes, like the canvas bed
    // (allow-listed in themeTokens.test.ts).
    'className="flex items-center justify-center overflow-hidden rounded-bb-control bg-white shadow-[inset_0_0_0_1px_rgb(var(--bb-border))]"',
    // The library row's select part sits in a drop-target row beside its unload button; an art tile sits
    // in a drag source (a click does nothing by design).
    '<button onClick={() => setSelectedLibrary(library.library_id)}',
    '<button type="button"',
    // The library search field (icon, placeholder, no visible label), as the hotkey search.
    '<input type="text"',
  ],
  'CraftgineerPanel.tsx': [
    // A connected library preview on white paper in both themes (allow-listed in themeTokens.test.ts).
    'className="flex h-28 items-center justify-center overflow-hidden rounded-bb-control bg-white"',
    // The library search field (icon, placeholder, no visible label), as the hotkey search.
    "<input aria-label={t(`${prefix}.${packs ? 'pack_search' : 'search'}`)}",
  ],
  'TextControls.tsx': [
    // The i18n key of the Uppercase toggle, not a text-transform class.
    "label={t('panels.text_properties.uppercase')}",
  ],
  'MenuBar.tsx': [
    // Menu bar titles, submenu, item and check item keep native menu bar semantics (open on click,
    // hover between titles, submenus); no shared part draws a menu bar.
    '<button className={menuTriggerClass(open)} onClick={onToggle}>',
    '<button ref={buttonRef} type="button" aria-haspopup="menu" aria-expanded={open}',
    '<button className={menuItemClass(disabled)} onClick={disabled ? undefined : onClick} disabled={disabled}>',
    '<button className={menuItemClass(disabled)} onClick={disabled ? undefined : onClick}',
  ],
  'MainToolbar.tsx': [
    // The Design | Run switch: pressed-segment buttons with their own tooltips; SegmentedControl is a
    // radio group with arrow-key roving, which would change the Tab order.
    '<button data-testid="mode-design"',
    '<button data-testid="mode-run"',
    // A stop control keeps the solid stop colour.
    '<button data-testid="toolbar-emergency-stop"',
    // The 9 px digit of the 14 px Run badge; the smallest type token (11 px) does not fit it.
    '<span className="absolute -bottom-1 -right-1 flex h-3.5 min-w-3.5 items-center justify-center rounded-full border border-bb-panel bg-bb-accent px-0.5 text-[9px] font-bold leading-none text-bb-on-accent tabular-nums">',
    // The job sweep is a gradient of the accent token, not a palette colour.
    '<div className="h-full w-[30%] animate-bb-sweep bg-gradient-to-r from-transparent via-bb-accent to-transparent" />',
  ],
  'RemoteHostPanel.tsx': [
    // A stop control keeps the solid stop colour.
    '<button type="button"',
    // An emptied baud rate reads 0 and blocks Connect, as before; NumberInput would keep the last rate
    // and let Connect send it.
    '<input type="number"',
  ],
  'BslBoardPanel.tsx': [
    // The collapsible service tools header (title, hint, caret, aria-expanded); no shared disclosure part.
    '<button type="button" aria-expanded={open} onClick={toggle}',
  ],
  'BslWorkLight.tsx': [
    // On and Off drawn as segments where neither may be pressed (the machine does not report the light);
    // SegmentedControl always has one value.
    '{levels.map(level => <button key={level} type="button" aria-pressed={light === level}',
  ],
  'JogDial.tsx': [
    // Jog segments placed by measured coordinates with press-and-hold pointer handling.
    '<button type="button"',
  ],
  'LibraryDrawer.tsx': [
    // Library tabs in a 2 x 2 grid with roving focus (the case TabBar's tabButtonClass is shared for).
    '<button data-testid={`library-tab-${value.id}`}',
    // Provider pressed-segment toggle; SegmentedControl would change keyboard behaviour.
    '<button key={value}',
  ],
  'AppShell.tsx': [
    // The thin dock recovery strips are also drop targets for a dragged panel.
    '<button data-testid={`open-${side}-dock`}',
    '<button data-testid="open-bottom-dock"',
  ],
  'PanelColumn.tsx': [
    // The panel title is a drag source (mouse down starts the panel drag).
    '<button type="button"',
  ],
  'GridSpacingControl.tsx': [
    // String draft committed on blur or Enter, with its own -/+ buttons.
    '<input type="number"',
  ],
  'StatusBar.tsx': [
    // The zoom readout is a text button in the 24 px status bar; the shared Button is 28 px tall.
    '<button onClick={handleZoomToFit}',
  ],
  'LayerList.tsx': [
    // Colour swatches: the quick-edit swatch places the picker by its own rect; palette swatches draw
    // the colour itself (dashed for tool colours).
    '<button data-testid="quick-edit-color"',
    '<button type="button"',
  ],
  'LayerTabs.tsx': [
    // A layer tab is a drag source; its inline rename field and its eye sit inside it (the eye lets a drag
    // pass while a tab is dragged).
    '<button onClick={(e) => handleTabClick(layer.id, e.shiftKey)}',
    "<input aria-label={t('panels.properties.name')}",
    '<button type="button"',
  ],
  'OutlinerPanel.tsx': [
    // Inline rename field and 18 px tree disclosure chevrons inside draggable tree rows; IconButton is
    // 24 px at its smallest and TextInput has a visible label.
    '<input data-testid={`outliner-${target.kind}-rename-input`}',
    "<button aria-label={expanded ? t('panels.outliner.collapse_group') : t('panels.outliner.expand_group')}",
    "<button aria-label={expanded ? t('panels.outliner.collapse_layer') : t('panels.outliner.expand_layer')}",
  ],
  'SelectionPickerPopover.tsx': [
    // A listbox option row (active descendant, hover sets the active row).
    '<button role="option"',
  ],
  'FontPicker.tsx': [
    // The font combobox search field (icon, active descendant) and its listbox option rows.
    '<input role="combobox"',
    '<button onClick={() => chooseFont(font)}',
  ],
  'DepthMapFields.tsx': [
    // Empty means the default; the controlled NumberInput cannot hold an empty value.
    '<input type="number"',
  ],
  'GalvoCutFields.tsx': [
    // Empty means the source default (shown as placeholder); NumberInput cannot hold an empty value.
    '<input type="number"',
  ],
  'DeviceSettingsDialog.tsx': [
    // Inline edit field of a GRBL key/value row; the key beside it is its label.
    '<input type="text"',
    // Selectable profile list row with its Active marker (aria-current), as approved with Devices.
    '<button onClick={() => handleSelectProfile(profile)}',
  ],
  'WelcomeDialog.tsx': [
    // The startup screen draws its close and the two sister sites' brand buttons from WelcomeDialog.css.
    '<button onClick={closeDialog}',
    '<button onClick={() => openExternal(CRAFTGINEER_URL)}',
    '<button onClick={() => openExternal(PRINTCUTCARVE_URL)}',
  ],
};

/** Components whose `title` prop is a heading, not a native tooltip. */
const HEADING_TITLE_TAGS = new Set([
  'Section', 'SectionCard', 'PlainSection', 'MovableResizableDialogFrame', 'DialogSection', 'DialogSectionHeader',
  'DeviceSection', 'EmptyState', 'GalvoCard', 'BslResult', 'MachineStateBanner',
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

function violations(
  file: string,
  src: string,
  allowed: Record<string, string[]> = ALLOWED,
): string[] {
  return findAppearanceViolations(file, src, allowed[file] ?? [], HEADING_TITLE_TAGS, SWEEP_EXTRA_RULES);
}

/** Allow-list entries that are only `<button` or `<input`, which would let any raw element through. */
function bareAllowances(allowed: Record<string, string[]>): string[] {
  return Object.entries(allowed).flatMap(([file, lines]) =>
    lines.filter((line) => /^<(button|input)$/.test(line.replace(/\s+/g, ''))).map((line) => `${file}: ${line}`));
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
    const found = Object.entries(FILES).flatMap(([file, src]) => violations(file, src));
    expect(found).toEqual([]);
  });

  it('every allow-list entry names its element, never a bare <button or <input', () => {
    expect(bareAllowances(ALLOWED)).toEqual([]);
    expect(bareAllowances({ 'sample.tsx': ['<button', ' <input ', '<button type="button"'] })).toEqual([
      'sample.tsx: <button',
      'sample.tsx:  <input ',
    ]);
  });

  it('every allow-listed element line is unique in its file', () => {
    // A `title=` entry may cover the same attribute in two layouts; an element line names one element.
    const repeated = Object.entries(ALLOWED).flatMap(([file, lines]) => {
      const src = FILES[file] ?? '';
      return lines.filter((line) => line.startsWith('<')).filter((line) => src.split('\n').filter((l) => l.trim() === line).length > 1).map((line) => `${file}: ${line}`);
    });
    expect(repeated).toEqual([]);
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

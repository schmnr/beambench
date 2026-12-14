import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

const themeCss = readFileSync('src/index.css', 'utf8');

type Rgb = readonly [number, number, number];

function themeVariables(theme: 'dark' | 'light'): Record<string, string> {
  const selector = theme === 'dark'
    ? /:root,\s*html\[data-theme='dark'\]\s*\{([^}]*)\}/
    : /html\[data-theme='light'\]\s*\{([^}]*)\}/;
  const block = themeCss.match(selector)?.[1];
  if (!block) throw new Error(`Missing ${theme} theme block`);

  return Object.fromEntries(
    [...block.matchAll(/--([\w-]+):\s*([^;]+);/g)].map((match) => [match[1], match[2].trim()]),
  );
}

function rgb(variables: Record<string, string>, token: string): Rgb {
  const value = variables[token];
  if (!value) throw new Error(`Missing --${token}`);
  const channels = value.split(/\s+/).map(Number);
  if (channels.length !== 3 || channels.some((channel) => !Number.isFinite(channel))) {
    throw new Error(`--${token} is not an RGB channel triplet: ${value}`);
  }
  return channels as unknown as Rgb;
}

function relativeLuminance(color: Rgb): number {
  const [red, green, blue] = color.map((channel) => {
    const normalized = channel / 255;
    return normalized <= 0.04045
      ? normalized / 12.92
      : ((normalized + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * red + 0.7152 * green + 0.0722 * blue;
}

function contrastRatio(foreground: Rgb, background: Rgb): number {
  const foregroundLuminance = relativeLuminance(foreground);
  const backgroundLuminance = relativeLuminance(background);
  const lighter = Math.max(foregroundLuminance, backgroundLuminance);
  const darker = Math.min(foregroundLuminance, backgroundLuminance);
  return (lighter + 0.05) / (darker + 0.05);
}

describe('theme tokens', () => {
  const dark = themeVariables('dark');
  const light = themeVariables('light');

  it('locks the approved dark palette', () => {
    expect(Object.fromEntries([
      'bb-bg',
      'bb-bg-alt',
      'bb-input',
      'bb-panel',
      'bb-panel-header',
      'bb-surface',
      'bb-surface-2',
      'bb-surface-3',
      'bb-surface-elevated',
      'bb-border',
      'bb-control-border',
      'bb-hover',
      'bb-accent',
      'bb-accent-hover',
      'bb-error',
      'bb-error-hover',
      'bb-warning',
      'bb-text',
      'bb-text-muted',
      'bb-text-dim',
      'bb-text-disabled',
      'bb-track',
      'bb-button-border',
      'bb-text-soft',
      'bb-state-ready',
    ].map((token) => [token, dark[token]]))).toEqual({
      'bb-bg': '12 16 17',
      'bb-bg-alt': '18 23 24',
      'bb-input': '13 17 18',
      'bb-panel': '22 27 29',
      'bb-panel-header': '30 37 40',
      'bb-surface': '22 27 29',
      'bb-surface-2': '30 37 40',
      'bb-surface-3': '39 47 51',
      'bb-surface-elevated': '34 42 45',
      'bb-border': '36 44 47',
      'bb-control-border': '97 112 117',
      'bb-hover': '39 47 51',
      'bb-accent': '45 212 222',
      'bb-accent-hover': '34 190 200',
      'bb-error': '220 38 38',
      'bb-error-hover': '239 68 68',
      'bb-warning': '245 158 11',
      'bb-text': '232 234 237',
      'bb-text-muted': '138 153 158',
      'bb-text-dim': '116 131 138',
      'bb-text-disabled': '75 85 99',
      'bb-track': '13 17 18',
      'bb-button-border': '58 69 73',
      'bb-text-soft': '180 192 196',
      'bb-state-ready': '61 220 151',
    });
  });

  it('locks the approved light palette', () => {
    expect(light).toMatchObject({
      'bb-bg': '232 237 238',
      'bb-bg-alt': '244 247 247',
      'bb-input': '255 255 255',
      'bb-panel': '255 255 255',
      'bb-panel-header': '238 243 243',
      'bb-surface': '255 255 255',
      'bb-surface-2': '238 243 243',
      'bb-surface-3': '228 235 236',
      'bb-surface-elevated': '255 255 255',
      'bb-border': '213 222 223',
      'bb-control-border': '114 130 134',
      'bb-hover': '228 235 236',
      'bb-accent': '0 115 148',
      'bb-accent-hover': '0 103 133',
      'bb-on-accent': '255 255 255',
      'bb-text': '24 33 43',
      'bb-text-muted': '86 106 111',
      'bb-text-dim': '84 102 107',
      'bb-track': '228 235 236',
      'bb-button-border': '191 202 204',
      'bb-text-soft': '56 73 77',
      'bb-state-ready': '6 118 71',
      'bb-error-fg': '180 35 24',
      'bb-error-bg': '254 205 202',
      'bb-warning-fg': '181 71 8',
      'bb-warning-bg': '254 240 199',
      'bb-success-fg': '6 118 71',
      'bb-success-bg': '209 250 223',
      'bb-info-fg': '23 92 211',
      'bb-info-bg': '209 233 255',
    });
  });

  it('keeps approved text and status pairs at 4.5:1 or better', () => {
    const lightTextPairs: ReadonlyArray<readonly [string, string]> = [
      ...['bb-bg', 'bb-panel', 'bb-surface', 'bb-surface-2', 'bb-surface-3', 'bb-hover', 'bb-track'].flatMap(
        (background) => [
          ['bb-text', background] as const,
          ['bb-text-muted', background] as const,
          ['bb-text-dim', background] as const,
        ],
      ),
      ['bb-accent', 'bb-bg'],
      ['bb-accent', 'bb-panel'],
      ['bb-accent', 'bb-surface'],
      ['bb-on-accent', 'bb-accent'],
      ['bb-on-error', 'bb-error'],
      ['bb-on-warning', 'bb-warning'],
      ['bb-on-success', 'bb-success'],
      ['bb-error-fg', 'bb-error-bg'],
      ['bb-warning-fg', 'bb-warning-bg'],
      ['bb-success-fg', 'bb-success-bg'],
      ['bb-info-fg', 'bb-info-bg'],
    ];
    const darkSemanticPairs: ReadonlyArray<readonly [string, string]> = [
      ['bb-on-accent', 'bb-accent'],
      ['bb-on-error', 'bb-error'],
      ['bb-on-warning', 'bb-warning'],
      ['bb-on-success', 'bb-success'],
      ['bb-error-fg', 'bb-error-bg'],
      ['bb-warning-fg', 'bb-warning-bg'],
      ['bb-success-fg', 'bb-success-bg'],
      ['bb-info-fg', 'bb-info-bg'],
    ];

    for (const [foreground, background] of lightTextPairs) {
      expect(
        contrastRatio(rgb(light, foreground), rgb(light, background)),
        `light --${foreground} on --${background}`,
      ).toBeGreaterThanOrEqual(4.5);
    }
    for (const [foreground, background] of darkSemanticPairs) {
      expect(
        contrastRatio(rgb(dark, foreground), rgb(dark, background)),
        `dark --${foreground} on --${background}`,
      ).toBeGreaterThanOrEqual(4.5);
    }
  });

  it('keeps the caution button and the held fire button readable in both themes', () => {
    for (const [name, variables] of [['dark', dark], ['light', light]] as const) {
      // Button tone="caution": amber text on the raised background.
      expect(
        contrastRatio(rgb(variables, 'bb-warning'), rgb(variables, 'bb-surface-2')),
        `${name} --bb-warning on --bb-surface-2`,
      ).toBeGreaterThanOrEqual(4.5);
      // Held Hold to Fire: on-warning text on a solid amber fill.
      expect(
        contrastRatio(rgb(variables, 'bb-on-warning'), rgb(variables, 'bb-warning')),
        `${name} --bb-on-warning on --bb-warning`,
      ).toBeGreaterThanOrEqual(4.5);
    }
  });

  it('keeps control boundaries and focus indicators at 3:1 or better', () => {
    const boundaryPairs: ReadonlyArray<readonly [string, string]> = [
      ['bb-control-border', 'bb-bg'],
      ['bb-control-border', 'bb-input'],
      ['bb-control-border', 'bb-panel'],
      ['bb-control-border', 'bb-surface'],
      ['bb-accent', 'bb-bg'],
      ['bb-accent', 'bb-input'],
      ['bb-accent', 'bb-panel'],
      ['bb-accent', 'bb-surface'],
    ];

    // Structural --bb-border is intentionally not a control/focus boundary.
    expect(boundaryPairs.some(([foreground]) => foreground === 'bb-border')).toBe(false);
    for (const variables of [dark, light]) {
      for (const [foreground, background] of boundaryPairs) {
        expect(contrastRatio(rgb(variables, foreground), rgb(variables, background))).toBeGreaterThanOrEqual(3);
      }
    }
  });
});

const INTENTIONAL_RAW_COLORS: Readonly<Record<string, readonly string[]>> = {
  './App.tsx': ['bg-black/20'],
  './components/dialogs/CameraAlignmentDialog.tsx': ['bg-black/50', 'bg-black/60', 'border-white'],
  './components/dialogs/CameraCalibrationDialog.tsx': ['bg-black/50'],
  './components/dialogs/FeedbackReportDialog.tsx': ['bg-black/35'],
  './components/dialogs/LaserOnboardingDialog.tsx': ['bg-black/35'],
  './components/dialogs/PreviewWindow.tsx': ['bg-black/40', 'bg-black/50'],
  './components/layout/MenuBar.tsx': ['bg-black/50'],
  './components/layers/LayerList.tsx': ['bg-green-500', 'bg-white'],
  './components/machine/CameraWindow.tsx': ['bg-black/50'],
  './components/machine/LaserPanel.tsx': [
    'from-gray-500', 'from-green-500', 'from-red-500', 'from-yellow-500',
    'to-gray-700', 'to-green-700', 'to-red-700', 'to-yellow-700',
  ],
  './components/machine/MovePanel.tsx': ['bg-amber-500', 'bg-green-500', 'bg-red-500/5', 'border-red-500/50'],
  './components/panels/ArtLibraryPanel.tsx': ['bg-white'],
  // Artwork previews keep a white background regardless of the surrounding theme.
  './components/panels/CraftgineerPanel.tsx': ['bg-white'],
  './components/settings/AboutDialog.tsx': ['bg-black/50'],
  './components/settings/SettingsDialog.tsx': ['bg-white'],
  './components/settings/UpdateDialog.tsx': ['bg-black/50'],
  './components/shared/MovableResizableDialogFrame.tsx': ['bg-black/20'],
};

describe('theme token relationships', () => {
  const dark = themeVariables('dark');
  const light = themeVariables('light');

  it('makes dark panels lighter than the window', () => {
    expect(relativeLuminance(rgb(dark, 'bb-panel'))).toBeGreaterThan(relativeLuminance(rgb(dark, 'bb-bg')));
  });
  it('raises the active segment of a track above the track in both themes', () => {
    expect(dark['bb-raised']).toBeDefined();
    expect(light['bb-raised']).toBeDefined();
    expect(dark['bb-raised']).not.toBe(dark['bb-track']);
    expect(light['bb-raised']).not.toBe(light['bb-track']);
  });
  it('gives light theme a recessed track distinct from panels and inputs', () => {
    expect(light['bb-track']).not.toBe(light['bb-panel']);
    expect(light['bb-track']).not.toBe(light['bb-input']);
  });
  it('keeps muted text readable on every dark surface', () => {
    for (const bg of ['bb-bg', 'bb-panel', 'bb-surface-2', 'bb-surface-3', 'bb-surface-elevated']) {
      expect(contrastRatio(rgb(dark, 'bb-text-muted'), rgb(dark, bg)), bg).toBeGreaterThanOrEqual(4.5);
    }
  });
  it('never lets a floating layer be darker than the panel under it', () => {
    for (const v of [dark, light]) {
      expect(relativeLuminance(rgb(v, 'bb-surface-elevated'))).toBeGreaterThanOrEqual(relativeLuminance(rgb(v, 'bb-panel')));
    }
  });
});

describe('raw UI colors', () => {
  it('requires every production raw Tailwind color to be explicitly classified', () => {
    const sourceFiles = import.meta.glob('./**/*.{ts,tsx}', {
      eager: true,
      import: 'default',
      query: '?raw',
    }) as Record<string, string>;
    const rawColor = /\b(?:(?:text|bg|border|ring|outline|divide|placeholder|from|via|to)-(?:slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose)-(?:[0-9]{2,3})(?:\/[0-9]+)?|(?:text|bg|border)-(?:white|black)(?:\/[0-9]+)?|(?:bg|text|border)-\[#[0-9a-fA-F]{3,8}\])\b/g;
    const violations: string[] = [];

    for (const [path, source] of Object.entries(sourceFiles)) {
      if (path.includes('/__tests__/') || /\.test\.[jt]sx?$/.test(path)) continue;
      for (const match of source.matchAll(rawColor)) {
        const token = match[0];
        if (!INTENTIONAL_RAW_COLORS[path]?.includes(token)) {
          const line = source.slice(0, match.index).split('\n').length;
          violations.push(`${path}:${line} ${token}`);
        }
      }
    }

    expect(violations).toEqual([]);
  });
});

describe('wide bottom dock columns', () => {
  function rule(selector: string): string {
    const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const block = themeCss.match(new RegExp(`${escaped}\\s*\\{([^}]*)\\}`))?.[1];
    if (!block) throw new Error(`Missing rule ${selector}`);
    return block;
  }

  it('cancels the Section divider on Move columns, which divide with a left border instead', () => {
    // Section draws its divider as an inset box-shadow; a column must not get a stray top hairline.
    const block = rule(".bb-bottom-move > [data-bottom-section]");
    expect(block).toMatch(/border-top:\s*0;/);
    expect(block).toMatch(/box-shadow:\s*none;/);
  });
});

describe('forced colours (Windows high contrast)', () => {
  // Only a Windows machine with a contrast theme on can show this; jsdom has no forced colours.
  function forcedColorsBlock(): string {
    const start = themeCss.indexOf('@media (forced-colors: active)');
    if (start < 0) throw new Error('Missing @media (forced-colors: active) block');
    let depth = 0;
    for (let index = themeCss.indexOf('{', start); index < themeCss.length; index += 1) {
      if (themeCss[index] === '{') depth += 1;
      if (themeCss[index] === '}') depth -= 1;
      if (depth === 0) return themeCss.slice(start, index + 1);
    }
    throw new Error('Unclosed forced-colors block');
  }

  it('edges cards, fields, switches and the selected tab with a 1px CanvasText border', () => {
    const block = forcedColorsBlock();
    const edged = block.match(/([^{}]+)\{\s*border:\s*1px solid CanvasText;/)?.[1] ?? '';
    for (const selector of [
      '.rounded-bb-panel',
      'select',
      'textarea',
      "[role='combobox']",
      "[role='switch']",
      "[role='tab'][aria-selected='true']",
    ]) {
      expect(edged).toContain(selector);
    }
    expect(edged).toMatch(/input:not\(\[type='checkbox'\]\)/);
  });

  it('draws the focus outline in Highlight', () => {
    expect(forcedColorsBlock()).toMatch(/\*:focus-visible\s*\{\s*outline-color:\s*Highlight !important;/);
  });
});

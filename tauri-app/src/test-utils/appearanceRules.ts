/**
 * The stage 1 appearance rules shared by the Run mode and Design mode
 * appearance guards: type tokens, the radius scale, sentence-case headings,
 * theme colours, the one global focus style, the shared Select and app
 * tooltips. Each guard keeps its own file list and allow-list.
 */

export const APPEARANCE_RULES: { name: string; pattern: RegExp }[] = [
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

/**
 * Extra rules for the stage 4 sweep dialogs only (the Run and Design guards do
 * not pass them): shared Button parts, and shared TextInput, NumberInput or
 * Field for text and number fields. Checkbox, radio, range, file, colour and
 * hidden inputs are fine.
 */
export const SWEEP_EXTRA_RULES: { name: string; pattern: RegExp }[] = [
  { name: 'raw button', pattern: /<button\b/ },
  {
    name: 'raw text or number input',
    pattern: /<input\b(?![^>]*\btype=["'{]*(checkbox|radio|range|file|color|hidden)\b)/,
  },
];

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

export const collapseWhitespace = (text: string) => text.replace(/\s+/g, ' ').trim();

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
  return collapseWhitespace(src.slice(index, end));
}

/**
 * Every rule broken in `src`. `allowedLines` are exact lines (trimmed), or for
 * `title=` the whole attribute with whitespace collapsed. A `title` prop on a
 * tag in `headingTitleTags` is a heading, not a native tooltip.
 */
export function findAppearanceViolations(
  file: string,
  src: string,
  allowedLines: readonly string[],
  headingTitleTags: ReadonlySet<string>,
  extraRules: readonly { name: string; pattern: RegExp }[] = [],
): string[] {
  const allowed = new Set(allowedLines);
  const found: string[] = [];
  src.split('\n').forEach((raw, i) => {
    const line = raw.trim();
    if (allowed.has(line) || line.startsWith('//') || line.startsWith('*')) return;
    for (const rule of [...APPEARANCE_RULES, ...extraRules]) {
      if (rule.pattern.test(line)) found.push(`${file}:${i + 1} ${rule.name}: ${line}`);
    }
  });
  for (const match of src.matchAll(/\btitle=/g)) {
    const tag = enclosingTag(src, match.index);
    if (tag === null || headingTitleTags.has(tag)) continue;
    const attribute = attributeAt(src, match.index);
    if (allowed.has(attribute)) continue;
    found.push(`${file} native title on <${tag}>: ${attribute}`);
  }
  return found;
}


export const INSPECTOR_CARD_CLASS =
  'm-2 overflow-hidden rounded-bb-panel bg-bb-panel shadow-bb-panel';

export const INSPECTOR_SECTION_HEADER_CLASS =
  'text-label font-medium text-bb-text-muted';

export const INSPECTOR_TITLE_BAR_CLASS =
  'flex min-h-9 w-full items-center gap-2 border-b border-bb-border px-3';

export const INSPECTOR_TITLE_BAR_LABEL_CLASS =
  'text-label font-medium text-bb-text-muted';

export const INSPECTOR_TITLE_BAR_ICON_CLASS =
  'shrink-0 text-bb-accent';

export const INSPECTOR_HELP_TEXT_CLASS =
  'text-hint text-bb-text-muted';

export const WIDE_INSPECTOR_CARD_CLASS =
  'bb-wide-inspector-card';

/**
 * A block inside a padded inspector card: a Section flush with the card's own
 * padding, divided from the rows above it by a hairline.
 */
export const INSPECTOR_BLOCK_SECTION_CLASS =
  '!px-0 !pb-0 shadow-[inset_0_1px_0_rgb(var(--bb-border))]';

/**
 * A mode block inside the cut settings (Raster, Offset Fill, Vector, 3D Sliced,
 * Laser source).
 */
export const CUT_BLOCK_SECTION_CLASS = INSPECTOR_BLOCK_SECTION_CLASS;

/**
 * A Properties section (Arrange, Vector, Shape, ...). In the wide bottom dock each
 * section is a column: `index.css` gives it its padding and left rule, so the
 * hairline between stacked sections is dropped there.
 */
export function propertiesSectionClass(wide: boolean): string {
  return wide ? '!shadow-none' : INSPECTOR_BLOCK_SECTION_CLASS;
}

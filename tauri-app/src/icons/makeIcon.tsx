import type { Icon as PhosphorIcon } from '@phosphor-icons/react';
import type { FC, SVGAttributes } from 'react';

export type IconWeight = 'regular' | 'duotone' | 'fill' | 'bold';

export interface IconProps extends Omit<SVGAttributes<SVGSVGElement>, 'ref'> {
  size?: number;
  weight?: IconWeight;
  /** Accepted so existing call sites keep working; the icon set has fixed stroke weights. */
  strokeWidth?: number | string;
}

/** Icons sit on a 16 and 20 pixel grid. Other sizes are kept as given. */
export function snapIconSize(size: number): number {
  if (size <= 17) return 16;
  if (size <= 22) return 20;
  return size;
}

/** Small icons are outline; large icons are two-tone. */
export function defaultIconWeight(snappedSize: number): IconWeight {
  return snappedSize >= 20 ? 'duotone' : 'regular';
}

export function makeIcon(Phosphor: PhosphorIcon): FC<IconProps> {
  const Icon: FC<IconProps> = ({ size = 16, weight, strokeWidth: _strokeWidth, fill, ...rest }) => {
    const snapped = snapIconSize(size);
    // A call site that asks for a filled glyph with fill="currentColor" gets the fill weight.
    const wantsFill = fill !== undefined && fill !== 'none';
    return <Phosphor {...rest} size={snapped} weight={weight ?? (wantsFill ? 'fill' : defaultIconWeight(snapped))} />;
  };
  Icon.displayName = `Icon(${Phosphor.displayName ?? 'Phosphor'})`;
  return Icon;
}

import type { FC } from 'react';
import { defaultIconWeight, snapIconSize, type IconProps } from './makeIcon';

function Base({ size = 16, weight: _weight, strokeWidth: _strokeWidth, fill: _fill, children, ...rest }: IconProps) {
  const snapped = snapIconSize(size);
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      width={snapped}
      height={snapped}
      viewBox="0 0 18 18"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      {...rest}
    >
      {children}
    </svg>
  );
}

/** Arrow returning to a corner dot: the machine home action. */
export const MachineHome: FC<IconProps> = (props) => (
  <Base {...props}>
    <path d="M3.5 14.5V5.5M3.5 14.5h9" />
    <path d="M13.5 4.5l-6 6M7.5 6.5v4h4" />
    <circle cx="3.5" cy="14.5" r="1.6" fill="currentColor" fillOpacity={0.25} />
  </Base>
);

/** A camera with an alignment target in the lens. */
export const AlignCamera: FC<IconProps> = (props) => (
  <Base {...props}>
    <path d="M5 5l1.5-2h5L13 5h2a1.5 1.5 0 0 1 1.5 1.5v7A1.5 1.5 0 0 1 15 15H3a1.5 1.5 0 0 1-1.5-1.5v-7A1.5 1.5 0 0 1 3 5z" />
    <circle cx="9" cy="10" r="2.7" />
    <path d="M9 6.2v1.5m0 4.6v1.5M5.2 10h1.5m4.6 0h1.5" />
  </Base>
);

/** The image fitted inside the four corners of the bed. */
export const FitToBed: FC<IconProps> = (props) => (
  <Base {...props}>
    <path d="M2 6V3h3m8 0h3v3M2 12v3h3m8 0h3v-3" />
    <rect x="5" y="6" width="8" height="6" rx="1" fill="currentColor" fillOpacity={0.2} />
  </Base>
);

/** Dashed rectangle traced from a corner dot: the frame action. */
export const FrameTrace: FC<IconProps> = (props) => (
  <Base {...props}>
    <rect x="3" y="4" width="12" height="10" rx="1.5" strokeDasharray="2.6 2.4" />
    <circle cx="3" cy="4" r="2" fill="currentColor" fillOpacity={0.3} />
  </Base>
);

/** Diagonal strike used to mark a disabled toggle. */
export const Slash: FC<IconProps> = (props) => (
  <Base {...props}>
    <path d="M16.5 1.5l-15 15" />
  </Base>
);

/**
 * Dual star: five long tips alternating with five shorter ones, drawn from the
 * star tool's default geometry (valleys at 0.5, secondary tips at 0.7) so it
 * differs from the plain five-point star. Path on a 24 grid, scaled to 18.
 */
const DUAL_STAR_PATH =
  'M12 2 L13.5 7.2 L16.1 6.3 L16 9.1 L21.5 8.9 L17 12 L18.7 14.2 L16 14.9 L17.9 20.1 L13.5 16.8 L12 19 L10.5 16.8 L6.1 20.1 L8 14.9 L5.3 14.2 L7 12 L2.5 8.9 L8 9.1 L7.9 6.3 L10.5 7.2 Z';

export const DualStar: FC<IconProps> = (props) => {
  // Two-tone at 20 px and above, like the icon set's duotone weight (a 0.2 filled tone).
  const duotone = defaultIconWeight(snapIconSize(props.size ?? 16)) === 'duotone';
  return (
    <Base {...props}>
      <g transform="scale(0.75)" strokeWidth={2}>
        {duotone ? <path d={DUAL_STAR_PATH} fill="currentColor" stroke="none" opacity={0.2} /> : null}
        <path d={DUAL_STAR_PATH} />
      </g>
    </Base>
  );
};

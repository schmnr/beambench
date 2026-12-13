import type { FC } from 'react';
import { snapIconSize, type IconProps } from './makeIcon';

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

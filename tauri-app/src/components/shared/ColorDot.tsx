interface ColorDotProps {
  color: string;
  size?: number;
  /**
   * `square`: the layer colour mark (3 px radius, control-border ring).
   * `swatch`: the layer colour swatch (control radius, control-border ring). Default round.
   */
  shape?: 'circle' | 'square' | 'swatch';
}

export function ColorDot({ color, size = 10, shape = 'circle' }: ColorDotProps) {
  return (
    <span
      data-color-dot
      className={
        shape === 'square'
          ? 'inline-block shrink-0 rounded-[3px] shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]'
          : shape === 'swatch'
            ? 'inline-block shrink-0 rounded-bb-control shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]'
            : 'inline-block rounded-full shrink-0'
      }
      style={{ width: size, height: size, backgroundColor: color }}
    />
  );
}

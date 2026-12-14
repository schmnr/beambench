import { NinePointPicker } from '../shared/NinePointPicker';
import type { AnchorPoint } from '../../types/project';

interface JobOriginPickerProps {
  value: AnchorPoint;
  onChange: (value: AnchorPoint) => void;
  disabled?: boolean;
  labels: { group: string; anchors: Record<AnchorPoint, string> };
}

/**
 * A 3 x 3 grid of dots for the anchor the job is placed by. The selected
 * anchor shows a larger accent dot. Arrow keys move within the grid and stop
 * at its edges. The grid itself is the shared nine-point picker, boxed size.
 */
export function JobOriginPicker({ value, onChange, disabled = false, labels }: JobOriginPickerProps) {
  return <NinePointPicker value={value} onChange={onChange} disabled={disabled} labels={labels} />;
}

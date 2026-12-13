import type { ReactNode } from 'react';
import { DialogSectionHeader } from '../shared/DialogPrimitives';

/**
 * One section of the Devices dialog: sits directly on the dialog surface
 * under a DialogSectionHeader (its hairline separates the sections), with
 * the rows inset to line up with the heading.
 */
export function DeviceSection({
  title,
  description,
  actions,
  testId,
  children,
}: {
  title: ReactNode;
  description?: ReactNode;
  actions?: ReactNode;
  testId?: string;
  children: ReactNode;
}) {
  return (
    <section className="pt-4" data-testid={testId}>
      <DialogSectionHeader title={title} description={description} actions={actions} />
      <div className="space-y-1 px-3 pt-2">{children}</div>
    </section>
  );
}

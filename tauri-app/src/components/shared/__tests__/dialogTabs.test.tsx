import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { DialogTabs } from '../DialogPrimitives';

afterEach(cleanup);

const TABS = [
  { id: 'one', label: 'One' },
  { id: 'two', label: 'Two' },
] as const;

describe('DialogTabs', () => {
  it('gives each tab an id from idPrefix so a tab panel can be labelled by the active tab', () => {
    render(
      <>
        <DialogTabs tabs={TABS} activeTab="two" onChange={() => {}} idPrefix="dlg" />
        <div role="tabpanel" aria-labelledby="dlg-tab-two" />
      </>,
    );
    expect(screen.getByRole('tab', { name: 'One' })).toHaveAttribute('id', 'dlg-tab-one');
    expect(screen.getByRole('tab', { name: 'Two' })).toHaveAttribute('id', 'dlg-tab-two');
    expect(screen.getByRole('tab', { name: 'Two' })).toHaveAttribute('aria-controls', 'dlg-panel');
    expect(screen.getByRole('tabpanel', { name: 'Two' })).toBeInTheDocument();
  });

  it('adds no ids without idPrefix', () => {
    render(<DialogTabs tabs={TABS} activeTab="one" onChange={() => {}} />);
    expect(screen.getByRole('tab', { name: 'One' })).not.toHaveAttribute('id');
    expect(screen.getByRole('tab', { name: 'One' })).not.toHaveAttribute('aria-controls');
  });
});

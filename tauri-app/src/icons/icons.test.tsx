import { render } from '@testing-library/react';
import { expect, it } from 'vitest';
import * as Icons from './index';
import { defaultIconWeight, snapIconSize } from './makeIcon';

it('snaps sizes to the 16 and 20 grid', () => {
  expect([12, 13, 14, 15, 16, 17].map(snapIconSize)).toEqual([16, 16, 16, 16, 16, 16]);
  expect([18, 20, 22].map(snapIconSize)).toEqual([20, 20, 20]);
  expect(snapIconSize(24)).toBe(24);
});
it('is outline when small and two-tone when large', () => {
  expect(defaultIconWeight(16)).toBe('regular');
  expect(defaultIconWeight(20)).toBe('duotone');
  expect(defaultIconWeight(24)).toBe('duotone');
});
it('renders every exported icon as an svg of the snapped size', () => {
  for (const [name, Icon] of Object.entries(Icons)) {
    const { container, unmount } = render(<Icon size={14} />);
    const svg = container.querySelector('svg');
    expect(svg, name).not.toBeNull();
    expect(svg!.getAttribute('width'), name).toBe('16');
    unmount();
  }
});
it('is the only place the icon libraries are imported', () => {
  const sources = import.meta.glob('../**/*.{ts,tsx}', { eager: true, query: '?raw', import: 'default' }) as Record<string, string>;
  const offenders = Object.entries(sources)
    .filter(([path]) => !path.startsWith('./') && !path.includes('/icons/'))
    .filter(([, src]) => /from ['"](lucide-react|@phosphor-icons\/react)['"]/.test(src))
    .map(([path]) => path);
  expect(offenders).toEqual([]);
});

import { Crosshair, Focus, Home, Play, Star, Wind } from '../../icons';

export const macroIcons = { Play, Home, Crosshair, Focus, Star, Wind };

export function macroIconName(name?: string | null): keyof typeof macroIcons {
  return name && Object.prototype.hasOwnProperty.call(macroIcons, name) ? name as keyof typeof macroIcons : 'Play';
}

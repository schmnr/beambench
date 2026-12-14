import type { FC, ReactNode } from 'react';
import {
  Cable,
  Camera,
  Command,
  FileText,
  Layers3,
  ListTree,
  Move,
  Shapes,
  SlidersHorizontal,
  Swatches,
  Terminal,
  Zap,
} from '../icons';
import type { IconProps } from '../icons/makeIcon';
import { getPanelTypeId } from './panelRegistry';

/** One tab icon per registered panel type, drawn in every dock tab strip. */
export const PANEL_TAB_ICONS: Record<string, FC<IconProps>> = {
  cuts_layers: Layers3,
  properties: SlidersHorizontal,
  outliner: ListTree,
  move: Move,
  laser: Zap,
  camera: Camera,
  macros: Command,
  console: Terminal,
  material: Swatches,
  art_library: Shapes,
  connection_diagnostics: Cable,
  notes: FileText,
};

/** The tab icon for a panel instance (16 px two-tone, as the approved mockup draws tab icons), or none. */
export function panelTabIcon(panelInstanceId: string): ReactNode {
  const Icon = PANEL_TAB_ICONS[getPanelTypeId(panelInstanceId)];
  return Icon ? <Icon size={16} weight="duotone" /> : undefined;
}

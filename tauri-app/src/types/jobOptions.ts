export interface SessionJobOptions {
  cut_selected_graphics: boolean;
  use_selection_origin: boolean;
  selected_object_ids: string[];
  pause_between_layers?: boolean;
}

/** Preserve the exact object order because it can also determine the cut order. */
export function matchesRepeat(expected: SessionJobOptions, current: SessionJobOptions): boolean {
  return expected.cut_selected_graphics === current.cut_selected_graphics
    && expected.use_selection_origin === current.use_selection_origin
    && !!expected.pause_between_layers === !!current.pause_between_layers
    && expected.selected_object_ids.length === current.selected_object_ids.length
    && expected.selected_object_ids.every((id, index) => current.selected_object_ids[index] === id);
}

export function sessionJobOptions(
  options: {
    cut_selected_graphics: boolean;
    use_selection_origin: boolean;
    pause_between_layers?: boolean;
  },
  selectedObjectIds: string[],
): SessionJobOptions {
  return {
    cut_selected_graphics: options.cut_selected_graphics,
    use_selection_origin: options.use_selection_origin,
    selected_object_ids:
      options.cut_selected_graphics || options.use_selection_origin ? selectedObjectIds : [],
    ...(options.pause_between_layers ? { pause_between_layers: true } : {}),
  };
}

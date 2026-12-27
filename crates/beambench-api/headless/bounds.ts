// Each editor request queries a fresh scene once. Scanning its bounds avoids
// building a persistent desktop index for a single point or box selection.
// sceneIndex still performs visibility filtering and topmost-first ordering.
type Bounds = { minX: number; minY: number; maxX: number; maxY: number };

export default class SceneBounds<T extends Bounds> {
  private items: readonly T[] = [];

  load(items: readonly T[]) {
    this.items = items;
  }

  search(box: Bounds): T[] {
    return this.items.filter(
      (item) =>
        item.minX <= box.maxX &&
        item.maxX >= box.minX &&
        item.minY <= box.maxY &&
        item.maxY >= box.minY,
    );
  }
}

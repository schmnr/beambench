// Canvas2D operations used by the static workspace. The native side owns
// pixels and fonts. Handles are local to one render, never paths or URLs.
type Matrix = [number, number, number, number, number, number];
type Surface = { id: number; width: number; height: number };
declare function retainSurface(id: number): () => number;
declare function containsPoint(
  commands: number[],
  x: number,
  y: number,
  width: number,
  even: boolean,
): boolean;
declare function allocate(width: number, height: number): number;
declare function draw(id: number, command: string): void;
declare function pixels(id: number): Uint8Array;
declare function replacePixels(id: number, bytes: Uint8Array): void;
declare function textWidth(font: string, text: string): number;

class Picture {
  complete = false;
  onload?: () => void;
  onerror?: () => void;
  private native!: () => number;
  get id() {
    return this.native();
  }
  set src(handle: Surface) {
    const { id, width, height } = handle;
    this.native = retainSurface(id);
    Object.assign(this, { width, height, naturalWidth: width, naturalHeight: height });
    // Preloading drives decode directly. Do not retain DOM event closures.
    this.onload = this.onerror = undefined;
    this.complete = true;
  }
  async decode() {
    /* Rust supplies decoded pixels. */
  }
}

export class SurfaceCanvas {
  readonly dataset: Record<string, string> = {};
  width = 0;
  height = 0;
  private native!: () => number;
  get id() {
    return this.native();
  }
  private context?: Context;

  getContext(kind: string) {
    if (kind !== '2d') throw new Error('Expected a 2D drawing surface');
    if (!this.context) {
      this.native = retainSurface(allocate(this.width, this.height));
      // Keep the surface alive without a canvas -> context -> canvas cycle.
      const { width, height, native } = this;
      this.context = new Context({
        width,
        height,
        get id() {
          return native();
        },
      });
    }
    // Only the subset used by CanvasRenderer for a still frame is exposed.
    return this.context as unknown as CanvasRenderingContext2D;
  }
}

class Gradient {
  stops: [number, string][] = [];
  constructor(readonly points: number[]) {}
  addColorStop(at: number, color: string) {
    this.stops.push([at, color]);
  }
}

// Compact path opcodes shared with the native path builder.
class Path {
  commands: number[] = [];
  constructor(svg?: string) {
    // Use drawObjects' own vector parser and fallback for SVG paths.
    if (svg !== undefined) throw new Error('Use the portable path parser');
  }
  moveTo(x: number, y: number) {
    this.commands.push(0, x, y);
  }
  lineTo(x: number, y: number) {
    this.commands.push(1, x, y);
  }
  quadraticCurveTo(a: number, b: number, x: number, y: number) {
    this.commands.push(2, a, b, x, y);
  }
  bezierCurveTo(a: number, b: number, c: number, d: number, x: number, y: number) {
    this.commands.push(3, a, b, c, d, x, y);
  }
  closePath() {
    this.commands.push(4);
  }
  rect(x: number, y: number, w: number, h: number) {
    this.moveTo(x, y);
    this.lineTo(x + w, y);
    this.lineTo(x + w, y + h);
    this.lineTo(x, y + h);
    this.closePath();
  }
  roundRect(x: number, y: number, w: number, h: number, r: number) {
    const quarter = Math.PI / 2;
    this.moveTo(x + r, y);
    this.arc(x + w - r, y + r, r, -quarter, 0);
    this.arc(x + w - r, y + h - r, r, 0, quarter);
    this.arc(x + r, y + h - r, r, quarter, Math.PI);
    this.arc(x + r, y + r, r, Math.PI, 3 * quarter);
    this.closePath();
  }
  arc(x: number, y: number, radius: number, start: number, end: number, reverse = false) {
    this.ellipse(x, y, radius, radius, 0, start, end, reverse);
  }
  ellipse(
    x: number,
    y: number,
    rx: number,
    ry: number,
    angle: number,
    start: number,
    end: number,
    reverse = false,
  ) {
    const tau = 2 * Math.PI;
    let sweep = end - start;
    if (reverse) sweep = sweep <= -tau ? -tau : ((sweep % tau) - tau) % tau;
    else sweep = sweep >= tau ? tau : ((sweep % tau) + tau) % tau;
    const count = Math.max(1, Math.ceil(Math.abs(sweep) / (Math.PI / 2)));
    const step = sweep / count,
      k = (4 / 3) * Math.tan(step / 4);
    const point = (a: number, tangent = 0) => {
      const u = rx * (Math.cos(a) - tangent * Math.sin(a));
      const v = ry * (Math.sin(a) + tangent * Math.cos(a));
      return [
        x + u * Math.cos(angle) - v * Math.sin(angle),
        y + u * Math.sin(angle) + v * Math.cos(angle),
      ];
    };
    this.commands.push(this.commands.length ? 1 : 0, ...point(start));
    for (let i = 0; i < count; i++) {
      const a = start + i * step;
      this.commands.push(3, ...point(a, k), ...point(a + step, -k), ...point(a + step));
    }
  }
}

class Context extends Path {
  matrix: Matrix = [1, 0, 0, 1, 0, 0];
  strokeStyle = '#000';
  fillStyle = '#000';
  globalAlpha = 1;
  globalCompositeOperation = 'source-over';
  filter = 'none';
  lineWidth = 1;
  lineCap = 'butt';
  lineJoin = 'miter';
  dash: number[] = [];
  font = '10px sans-serif';
  textAlign = 'start';
  textBaseline = 'alphabetic';
  imageSmoothingEnabled = true;
  private clipping: object | null = null;
  private stack: object[] = [];

  constructor(readonly canvas: Surface) {
    super();
  }
  save() {
    // The current path is not part of the Canvas2D save/restore stack.
    const { canvas, commands, stack, ...state } = this;
    stack.push(state);
  }
  restore() {
    if (this.stack.length) Object.assign(this, this.stack.pop());
  }
  setLineDash(dash: number[]) {
    this.dash = dash.length % 2 ? [...dash, ...dash] : dash;
  }
  setTransform(a: number, b: number, c: number, d: number, x: number, y: number) {
    this.matrix = [a, b, c, d, x, y];
  }
  transform(a: number, b: number, c: number, d: number, x: number, y: number) {
    const [u, v, w, z, tx, ty] = this.matrix;
    this.setTransform(
      u * a + w * b,
      v * a + z * b,
      u * c + w * d,
      v * c + z * d,
      u * x + w * y + tx,
      v * x + z * y + ty,
    );
  }
  translate(x: number, y: number) {
    this.transform(1, 0, 0, 1, x, y);
  }
  rotate(r: number) {
    this.transform(Math.cos(r), Math.sin(r), -Math.sin(r), Math.cos(r), 0, 0);
  }
  scale(x: number, y: number) {
    this.transform(x, 0, 0, y, 0, 0);
  }
  createLinearGradient(...points: number[]) {
    return new Gradient(points);
  }
  createRadialGradient(...points: number[]) {
    return new Gradient(points);
  }
  beginPath() {
    this.commands = [];
  }
  isPointInPath(path: Path, x: number, y: number, rule?: string) {
    return containsPoint(path.commands, x, y, 0, rule === 'evenodd');
  }
  isPointInStroke(path: Path, x: number, y: number) {
    return containsPoint(path.commands, x, y, this.lineWidth, false);
  }
  clip(rule?: string) {
    this.clipping = {
      path: this.commands.slice(),
      matrix: this.matrix,
      even: rule === 'evenodd',
      outer: this.clipping,
    };
  }

  private send(shape: object, stroke = false) {
    draw(
      this.canvas.id,
      JSON.stringify({
        ...shape,
        matrix: this.matrix,
        clip: this.clipping,
        alpha: this.globalAlpha,
        blend: this.globalCompositeOperation,
        invert: this.filter === 'invert(1)',
        style: stroke ? this.strokeStyle : this.fillStyle,
        stroke: stroke
          ? { width: this.lineWidth, cap: this.lineCap, join: this.lineJoin, dash: this.dash }
          : undefined,
      }),
    );
  }
  fill(path?: Path | CanvasFillRule, rule?: CanvasFillRule) {
    this.send({
      path: path instanceof Path ? path.commands : this.commands,
      evenodd: path === 'evenodd' || rule === 'evenodd',
    });
  }
  stroke(path?: Path) {
    this.send({ path: (path ?? this).commands }, true);
  }
  fillRect(x: number, y: number, w: number, h: number) {
    this.send({ rect: [x, y, w, h] });
  }
  strokeRect(x: number, y: number, w: number, h: number) {
    this.send({ rect: [x, y, w, h] }, true);
  }
  clearRect(x: number, y: number, w: number, h: number) {
    this.send({ rect: [x, y, w, h], clear: true });
  }
  measureText(text: string) {
    return { width: textWidth(this.font, String(text)) };
  }
  private label(text: string, x: number, y: number) {
    return {
      text: {
        value: String(text),
        x,
        y,
        font: this.font,
        align: this.textAlign,
        baseline: this.textBaseline,
      },
    };
  }
  fillText(text: string, x: number, y: number) {
    this.send(this.label(text, x, y));
  }
  strokeText(text: string, x: number, y: number) {
    this.send(this.label(text, x, y), true);
  }
  drawImage(
    image: Surface,
    x: number,
    y: number,
    w = image.width,
    h = image.height,
    ...destination: number[]
  ) {
    if (destination.length === 4) {
      const [dx, dy, dw, dh] = destination;
      if (!w || !h) return;
      this.save();
      this.beginPath();
      this.rect(dx, dy, dw, dh);
      this.clip();
      this.drawImage(
        image,
        dx - (x * dw) / w,
        dy - (y * dh) / h,
        (image.width * dw) / w,
        (image.height * dh) / h,
      );
      this.restore();
      return;
    }
    this.send({ image: image.id, rect: [x, y, w, h], smooth: this.imageSmoothingEnabled });
  }
  getImageData(x: number, y: number, w: number, h: number) {
    if (x || y || w !== this.canvas.width || h !== this.canvas.height)
      throw new Error('Expected whole image');
    return { data: new Uint8ClampedArray(pixels(this.canvas.id).buffer) };
  }
  putImageData({ data }: { data: Uint8ClampedArray }, x: number, y: number) {
    if (x || y) throw new Error('Expected whole image');
    replacePixels(this.canvas.id, new Uint8Array(data.buffer));
  }
}

Object.assign(globalThis, {
  // The desktop emits a one-time warning when using its portable SVG parser.
  console: { warn() {}, error() {}, log() {} },
  Image: Picture,
  HTMLImageElement: Picture,
  HTMLCanvasElement: SurfaceCanvas,
  Path2D: Path,
  document: {
    createElement(kind: string) {
      if (kind !== 'canvas') throw new Error('Expected a canvas');
      return new SurfaceCanvas();
    },
  },
});

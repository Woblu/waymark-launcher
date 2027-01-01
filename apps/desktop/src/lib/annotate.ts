// What the screenshot editor can put on a picture, and how each is drawn. Every
// position is in the picture's own pixels, so what's saved matches what was seen
// whatever size it was shown at.

export type Point = { x: number; y: number };
export type Box = { x: number; y: number; width: number; height: number };
export type Shape = 'arrow' | 'line' | 'box' | 'oval';

// One type each, so TypeScript can rule both out.
type Stroke<Kind> = { kind: Kind; color: string; size: number; points: Point[] };

export type Mark =
  | Stroke<'pen'>
  | Stroke<'marker'>
  | { kind: Shape; color: string; size: number; from: Point; to: Point }
  | { kind: 'hide'; size: number; from: Point; to: Point }
  | { kind: 'text'; color: string; size: number; at: Point; text: string };

export interface Edit {
  marks: Mark[];
  /** The part that's kept, or null for all of it. */
  crop: Box | null;
}

const FONT = "'Libre Franklin Variable', sans-serif";
/** Letters are this many times taller than a line drawn at the same setting is wide. */
const LETTER = 7;
const LINE_HEIGHT = 1.2;

/** How wide a line is at a size from 1 to 10, so it looks the same on any picture. */
export const strokeFor = (setting: number, picture: { width: number; height: number }) => Math.max(1, (Math.max(picture.width, picture.height) / 1000) * setting);

export const fontFor = (size: number) => `700 ${size * LETTER}px ${FONT}`;
export const letterHeight = (size: number) => size * LETTER * LINE_HEIGHT;

/** A box between two corners, whichever way it was dragged. */
export function between(from: Point, to: Point): Box {
  return { x: Math.min(from.x, to.x), y: Math.min(from.y, to.y), width: Math.abs(from.x - to.x), height: Math.abs(from.y - to.y) };
}

/** Keeps a box inside the picture and on whole pixels. */
export function within(box: Box, picture: { width: number; height: number }): Box {
  const x = Math.round(Math.min(Math.max(box.x, 0), picture.width - 1));
  const y = Math.round(Math.min(Math.max(box.y, 0), picture.height - 1));
  return {
    x,
    y,
    width: Math.max(1, Math.round(Math.min(box.width, picture.width - x))),
    height: Math.max(1, Math.round(Math.min(box.height, picture.height - y))),
  };
}

/** With Shift held: a square, a circle, or a line at a multiple of 45 degrees. */
export function straight(kind: Mark['kind'], from: Point, to: Point): Point {
  const [dx, dy] = [to.x - from.x, to.y - from.y];
  if (kind === 'line' || kind === 'arrow') {
    const step = Math.PI / 4;
    const angle = Math.round(Math.atan2(dy, dx) / step) * step;
    const length = Math.hypot(dx, dy);
    return { x: from.x + Math.cos(angle) * length, y: from.y + Math.sin(angle) * length };
  }
  const side = Math.max(Math.abs(dx), Math.abs(dy));
  return { x: from.x + side * (Math.sign(dx) || 1), y: from.y + side * (Math.sign(dy) || 1) };
}

let measurer: CanvasRenderingContext2D | null = null;
function textWidth(text: string, size: number): number {
  measurer ??= document.createElement('canvas').getContext('2d')!;
  measurer.font = fontFor(size);
  return Math.max(...text.split('\n').map((line) => measurer!.measureText(line).width));
}

/** The space a mark takes up. */
export function bounds(mark: Mark): Box {
  if (mark.kind === 'text') return { ...mark.at, width: textWidth(mark.text, mark.size), height: letterHeight(mark.size) * mark.text.split('\n').length };
  if (mark.kind === 'pen' || mark.kind === 'marker') {
    const xs = mark.points.map((point) => point.x);
    const ys = mark.points.map((point) => point.y);
    return between({ x: Math.min(...xs), y: Math.min(...ys) }, { x: Math.max(...xs), y: Math.max(...ys) });
  }
  return between(mark.from, mark.to);
}

function toSegment(point: Point, from: Point, to: Point): number {
  const [dx, dy] = [to.x - from.x, to.y - from.y];
  const length = dx * dx + dy * dy;
  const along = length ? Math.min(1, Math.max(0, ((point.x - from.x) * dx + (point.y - from.y) * dy) / length)) : 0;
  return Math.hypot(point.x - from.x - along * dx, point.y - from.y - along * dy);
}

/** Whether a click lands on a mark. `slack` makes thin lines easier to catch. */
export function touches(mark: Mark, point: Point, slack: number): boolean {
  const reach = mark.size / 2 + slack;
  if (mark.kind === 'pen' || mark.kind === 'marker') {
    const wide = mark.kind === 'marker' ? reach + mark.size * 2 : reach;
    if (mark.points.length === 1) return Math.hypot(point.x - mark.points[0].x, point.y - mark.points[0].y) <= wide;
    return mark.points.some((each, index) => index > 0 && toSegment(point, mark.points[index - 1], each) <= wide);
  }
  if (mark.kind === 'line' || mark.kind === 'arrow') return toSegment(point, mark.from, mark.to) <= reach;
  const { x, y, width, height } = bounds(mark);
  return point.x >= x - reach && point.y >= y - reach && point.x <= x + width + reach && point.y <= y + height + reach;
}

export function moved(mark: Mark, dx: number, dy: number): Mark {
  const shift = (point: Point) => ({ x: point.x + dx, y: point.y + dy });
  if (mark.kind === 'text') return { ...mark, at: shift(mark.at) };
  if (mark.kind === 'pen' || mark.kind === 'marker') return { ...mark, points: mark.points.map(shift) };
  return { ...mark, from: shift(mark.from), to: shift(mark.to) };
}

function trace(context: CanvasRenderingContext2D, points: Point[]) {
  context.beginPath();
  context.moveTo(points[0].x, points[0].y);
  // Curves through the middle of each step, so a quick stroke isn't all corners.
  for (let at = 1; at < points.length - 1; at++) {
    const [here, next] = [points[at], points[at + 1]];
    context.quadraticCurveTo(here.x, here.y, (here.x + next.x) / 2, (here.y + next.y) / 2);
  }
  const last = points[points.length - 1];
  context.lineTo(last.x, last.y);
  context.stroke();
}

/** Big squares over part of the picture, from the picture itself, so nothing under them can be read. */
function hide(context: CanvasRenderingContext2D, picture: CanvasImageSource, area: Box, size: number) {
  const block = Math.max(8, size * 6);
  const columns = Math.max(1, Math.round(area.width / block));
  const rows = Math.max(1, Math.round(area.height / block));
  const small = document.createElement('canvas');
  small.width = columns;
  small.height = rows;
  const shrink = small.getContext('2d')!;
  shrink.imageSmoothingQuality = 'high';
  shrink.drawImage(picture, area.x, area.y, area.width, area.height, 0, 0, columns, rows);
  context.imageSmoothingEnabled = false;
  context.drawImage(small, area.x, area.y, area.width, area.height);
  context.imageSmoothingEnabled = true;
}

export function draw(context: CanvasRenderingContext2D, mark: Mark, picture: CanvasImageSource, size: { width: number; height: number }) {
  context.save();
  context.lineCap = 'round';
  context.lineJoin = 'round';
  context.lineWidth = mark.size;
  if (mark.kind !== 'hide') context.strokeStyle = context.fillStyle = mark.color;
  switch (mark.kind) {
    case 'pen':
      trace(context, mark.points);
      break;
    case 'marker':
      // See-through rather than darkening like ink, which would vanish on a picture of the night.
      context.globalAlpha = 0.4;
      context.lineWidth = mark.size * 5;
      context.lineCap = 'butt';
      trace(context, mark.points);
      break;
    case 'line':
      trace(context, [mark.from, mark.to]);
      break;
    case 'arrow': {
      const angle = Math.atan2(mark.to.y - mark.from.y, mark.to.x - mark.from.x);
      const head = Math.min(mark.size * 5, Math.hypot(mark.to.x - mark.from.x, mark.to.y - mark.from.y));
      const back = (turn: number, by: number) => ({ x: mark.to.x - Math.cos(angle + turn) * by, y: mark.to.y - Math.sin(angle + turn) * by });
      trace(context, [mark.from, back(0, head * 0.7)]);
      context.beginPath();
      context.moveTo(mark.to.x, mark.to.y);
      for (const side of [back(0.5, head), back(-0.5, head)]) context.lineTo(side.x, side.y);
      context.closePath();
      context.fill();
      break;
    }
    case 'box': {
      const { x, y, width, height } = between(mark.from, mark.to);
      context.lineJoin = 'miter';
      context.strokeRect(x, y, width, height);
      break;
    }
    case 'oval': {
      const { x, y, width, height } = between(mark.from, mark.to);
      context.beginPath();
      context.ellipse(x + width / 2, y + height / 2, width / 2, height / 2, 0, 0, Math.PI * 2);
      context.stroke();
      break;
    }
    case 'hide': {
      const area = between(mark.from, mark.to);
      if (area.width >= 1 && area.height >= 1) hide(context, picture, within(area, size), mark.size);
      break;
    }
    case 'text': {
      context.font = fontFor(mark.size);
      context.textBaseline = 'top';
      // An outline in black or white, whichever the color stands out from.
      context.strokeStyle = lightness(mark.color) > 0.35 ? '#000' : '#fff';
      context.lineWidth = mark.size * 0.9;
      const lead = (letterHeight(mark.size) - mark.size * LETTER) / 2;
      mark.text.split('\n').forEach((line, index) => {
        const y = mark.at.y + lead + index * letterHeight(mark.size);
        context.strokeText(line, mark.at.x, y);
        context.fillText(line, mark.at.x, y);
      });
      break;
    }
  }
  context.restore();
}

export function lightness(color: string): number {
  const [r, g, b] = [1, 3, 5].map((at) => Number.parseInt(color.slice(at, at + 2), 16) / 255);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** The finished picture at its full size. */
export function finish(picture: CanvasImageSource, size: { width: number; height: number }, edit: Edit): HTMLCanvasElement {
  const kept = edit.crop ?? { x: 0, y: 0, ...size };
  const canvas = document.createElement('canvas');
  canvas.width = kept.width;
  canvas.height = kept.height;
  const context = canvas.getContext('2d')!;
  context.translate(-kept.x, -kept.y);
  context.drawImage(picture, 0, 0);
  for (const mark of edit.marks) draw(context, mark, picture, size);
  return canvas;
}

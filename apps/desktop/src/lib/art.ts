// Draws instance artwork as real low-resolution pixel art: a dithered dusk sky,
// flat stepped ridges with spruces, and a trail of lit stone markers. Each piece
// comes from the instance's name, so it's unique and stable, needs no image
// files, and uses nothing of Mojang's. It's the same technique as the website.
//
// An instance's own landscape also grows with it: stones light up along the way as
// it's played, mods grow the trees, and beating the dragon puts it among the stars.

type Rgb = [number, number, number];

/** What an instance's landscape shows of its story. */
export interface Growth {
  hours: number;
  mods: number;
  dragon: boolean;
}

/** Hours of play that light the first stones. After those it's one every `STONE_EVERY`. */
const FIRST_STONES = [0, 1, 3, 6, 10];
const STONE_EVERY = 5;
export const MOST_STONES = 25;

/** How many stones are lit after that long. */
export function stones(hours: number): number {
  const first = FIRST_STONES.filter((needed) => hours >= needed).length;
  if (first < FIRST_STONES.length) return first;
  return Math.min(MOST_STONES, first + Math.floor((hours - FIRST_STONES[first - 1]) / STONE_EVERY));
}

/** Hours of play until the next stone, or null once they're all lit. */
export function nextStone(hours: number): number | null {
  const lit = stones(hours);
  if (lit >= MOST_STONES) return null;
  const at = lit < FIRST_STONES.length ? FIRST_STONES[lit] : FIRST_STONES[FIRST_STONES.length - 1] + (lit - FIRST_STONES.length + 1) * STONE_EVERY;
  return at - hours;
}

/** How thick the forest is, next to one that doesn't grow. Steps, so a new mod or two redraws nothing. */
function forest(mods: number): number {
  const full = mods < 20 ? 0.3 + 0.7 * (mods / 20) : 1 + 0.45 * Math.log2(mods / 20);
  return Math.min(3, Math.round(full * 10) / 10);
}

/** The dragon as a constellation: stars across its width and height, then the lines between them. */
const DRAGON_STARS = [
  [0, 0.4], [0.13, 0.3], [0.24, 0.42], [0.37, 0.46], [0.57, 0.52], [0.73, 0.64], [0.87, 0.56], [1, 0.7],
  [0.26, 0], [0.45, 0.08], [0.66, 0.2], [0.42, 0.8], [0.58, 1],
] as const;
const DRAGON_LINES = [[0, 1], [1, 2], [2, 3], [3, 4], [4, 5], [5, 6], [6, 7], [3, 9], [9, 8], [9, 10], [10, 4], [3, 11], [11, 12], [12, 4]] as const;

interface Palette {
  sky: string[];
  ridges: [string, string, string, string];
}

const PALETTES: Palette[] = [
  {
    sky: ['#0a0e15', '#0d141e', '#111b28', '#172433', '#223245', '#3a4556', '#6a5a5c', '#a8745a', '#d9925a', '#efb36c'],
    ridges: ['#35444f', '#26333f', '#1b2632', '#131b25'],
  },
  {
    sky: ['#070f14', '#0a1a22', '#0e2730', '#14363f', '#1d4a52', '#2e6066', '#4f7f7c', '#82a596', '#b7c7a6', '#dcd9ac'],
    ridges: ['#2a5356', '#1e4045', '#152f35', '#0e2026'],
  },
  {
    sky: ['#0c0a14', '#14101f', '#1f1730', '#2e2042', '#442a52', '#633659', '#8c465a', '#b65c58', '#d97c58', '#eba262'],
    ridges: ['#4d3350', '#3a2642', '#2a1b33', '#1b1224'],
  },
  {
    sky: ['#090d10', '#0e171a', '#142226', '#1c3033', '#284340', '#3d5a50', '#5f7563', '#8f9375', '#b9ab84', '#d6bf94'],
    ridges: ['#3a4a3a', '#2b3a2e', '#1e2b23', '#131d18'],
  },
  {
    sky: ['#080b16', '#0d1324', '#131c34', '#1b2846', '#27375a', '#3b4c70', '#5c6a86', '#8a8b98', '#b7a8a0', '#d8c2a8'],
    ridges: ['#333f5a', '#262f47', '#1a2236', '#111726'],
  },
  {
    sky: ['#100a0c', '#1a0f12', '#27141a', '#381a22', '#4f2229', '#6f2d2e', '#973e33', '#bf5a3a', '#df7d45', '#f0a657'],
    ridges: ['#523030', '#3f2428', '#2d1a1f', '#1d1115'],
  },
];

const PAGE = '#0c1118';
const LIT = '#ffc36e';
const CORE = '#fff1d6';

const BAYER = [
  [0, 8, 2, 10],
  [12, 4, 14, 6],
  [3, 11, 1, 9],
  [15, 7, 13, 5],
];

const threshold = (x: number, y: number) => (BAYER[y % 4][x % 4] + 0.5) / 16;

function rgb(hex: string): Rgb {
  return [parseInt(hex.slice(1, 3), 16), parseInt(hex.slice(3, 5), 16), parseInt(hex.slice(5, 7), 16)];
}

const mix = (a: Rgb, b: Rgb, t: number): Rgb => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];

function hash(text: string): number {
  let value = 2166136261;
  for (let i = 0; i < text.length; i++) value = Math.imul(value ^ text.charCodeAt(i), 16777619);
  return value >>> 0;
}

function generator(seed: number): () => number {
  let state = seed;
  return () => {
    state = (state + 0x6d2b79f5) | 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function render(seed: string, width: number, height: number, growth?: Growth): ImageData {
  const image = new ImageData(width, height);
  const data = image.data;
  const base = hash(seed);
  const random = generator(base);
  const palette = PALETTES[base % PALETTES.length];
  const scale = height / 150;

  const put = (x: number, y: number, color: Rgb) => {
    if (x < 0 || y < 0 || x >= width || y >= height) return;
    const at = (y * width + x) * 4;
    data[at] = color[0];
    data[at + 1] = color[1];
    data[at + 2] = color[2];
    data[at + 3] = 255;
  };
  const get = (x: number, y: number): Rgb => {
    const at = (y * width + x) * 4;
    return [data[at], data[at + 1], data[at + 2]];
  };

  // Flat bands with a short dithered edge between each.
  // Short art gets fewer bands, or they'd read as stripes.
  const sky = palette.sky.filter((_, index) => height >= 130 || index % 2 === 1).map(rgb);
  const horizon = 96 * scale;
  for (let y = 0; y < height; y++) {
    const position = Math.min(1, y / horizon) * (sky.length - 1);
    const band = Math.min(sky.length - 2, Math.floor(position));
    const edge = Math.max(0, Math.min(1, (position - band - 0.4) / 0.6));
    for (let x = 0; x < width; x++) put(x, y, sky[edge > threshold(x, y) ? band + 1 : band]);
  }

  const stars = Math.round((width * height) / 400);
  const bright = rgb('#d6dde6');
  const dim = rgb('#5f6f80');
  for (let i = 0; i < stars; i++) {
    put(Math.floor(random() * width), Math.floor(random() * random() * 74 * scale), random() > 0.84 ? bright : dim);
  }

  if (growth?.dragon && height >= 60) drawDragon();

  function drawDragon() {
    const wide = Math.round(70 * scale);
    const tall = Math.round(34 * scale);
    // Low enough to be seen where wide pictures lose their top.
    const left = Math.round(width * 0.6 - wide / 2);
    const top = Math.round(50 * scale);
    const glow = rgb('#9d7bd8');
    for (let y = top - tall; y < top + tall * 2; y++) {
      for (let x = left - wide; x < left + wide * 2; x++) {
        if (x < 0 || y < 0 || x >= width || y >= height) continue;
        const distance = Math.hypot((x - left - wide / 2) / (wide * 0.95), (y - top - tall / 2) / (tall * 1.15));
        if (distance < 1 && (1 - distance) * 0.9 > threshold(x, y)) put(x, y, mix(get(x, y), glow, 0.24));
      }
    }
    const at = DRAGON_STARS.map(([x, y]) => [left + Math.round(x * wide), top + Math.round(y * tall)]);
    const line = rgb('#cdb8f2');
    for (const [from, to] of DRAGON_LINES) {
      const [[ax, ay], [bx, by]] = [at[from], at[to]];
      const steps = Math.max(Math.abs(bx - ax), Math.abs(by - ay), 1);
      for (let i = 0; i <= steps; i++) {
        const [x, y] = [Math.round(ax + ((bx - ax) * i) / steps), Math.round(ay + ((by - ay) * i) / steps)];
        if (x >= 0 && y >= 0 && x < width && y < height) put(x, y, mix(get(x, y), line, 0.5));
      }
    }
    const star = rgb('#ffffff');
    const size = Math.max(1, Math.round(scale * 1.6));
    for (const [x, y] of at) for (let dy = 0; dy < size; dy++) for (let dx = 0; dx < size; dx++) put(x + dx - (size >> 1), y + dy - (size >> 1), star);
  }

  const layers: [number, number, number, string, string | null, number][] = [
    [92, 12, 3, palette.ridges[0], '#ffffff', 0],
    [104, 11, 4, palette.ridges[1], null, 10],
    [115, 9, 5, palette.ridges[2], null, 26],
    [127, 7, 6, palette.ridges[3], null, 40],
    [140, 5, 8, PAGE, null, 34],
  ];

  const ridges = layers.map(([ground, amplitude, step, fill, rim, trees]) => {
    const color = rgb(fill);
    const rimColor = rim ? mix(color, rgb(rim), 0.12) : mix(color, rgb('#ffffff'), 0.05);
    const blockStep = Math.max(1, Math.round(step * Math.max(scale, 0.5)));
    const waves = [0, 1, 2, 3].map((i) => ({ f: (1.3 + random() * 1.5) * (i + 1), p: random() * 6.28, w: 1 / (i + 1) }));
    const heights: number[] = [];
    for (let x = 0; x < width; x++) {
      const snapped = Math.floor(x / blockStep) * blockStep;
      const noise = waves.reduce((sum, w) => sum + Math.sin((snapped / width) * 6.283 * w.f + w.p) * w.w, 0) / 1.9;
      heights.push(Math.round((ground + noise * amplitude) * scale));
    }
    for (let x = 0; x < width; x++) {
      for (let y = heights[x]; y < height; y++) put(x, y, color);
      if (fill !== PAGE) put(x, heights[x], rimColor);
    }
    const treeCount = Math.round((trees * width) / 480);
    const wanted = growth ? Math.round(treeCount * forest(growth.mods)) : treeCount;
    // The first trees use up the same numbers whether they stand yet or not, so
    // nothing else moves as the forest fills in. Later ones have their own.
    const more = generator(base ^ (trees * 7919 + 1));
    for (let i = 0; i < Math.max(treeCount, wanted) && height > 60; i++) {
      const next = i < treeCount ? random : more;
      const x = Math.floor(next() * width);
      const tall = Math.round((5 + next() * 5) * Math.max(scale, 0.6));
      if (i >= wanted) continue;
      for (let row = 0; row < tall; row++) {
        const half = Math.floor((row * 2.4) / tall);
        for (let dx = -half; dx <= half; dx++) put(x + dx, heights[x] - tall + row, color);
      }
    }
    return heights;
  });

  // The waymarks: a line of lit stones climbing back through the ridges.
  const lit = rgb(LIT);
  const core = rgb(CORE);
  const start = 0.8 + random() * 0.08;
  const stops = [
    { x: start, layer: 4, widths: [13, 10, 7, 4], light: 24 },
    { x: start - 0.134, layer: 3, widths: [9, 7, 5, 3], light: 17 },
    { x: start - 0.238, layer: 2, widths: [7, 5, 3], light: 12 },
    { x: start - 0.315, layer: 1, widths: [5, 3, 2], light: 8 },
    { x: start - 0.371, layer: 0, widths: [3, 2], light: 5 },
  ].slice(0, Math.min(height < 60 ? 2 : 5, growth ? stones(growth.hours) : 5));
  if (growth && height >= 60) {
    // Beyond the first five, stones light up all over the ridges, far ones first drawn.
    const wander = generator(base ^ 0x5b0f);
    const sizes = [
      { widths: [3, 2], light: 5 },
      { widths: [5, 3, 2], light: 7 },
      { widths: [5, 3, 2], light: 9 },
      { widths: [7, 5, 3], light: 12 },
    ];
    const extra: typeof stops = [];
    for (let i = 5; i < stones(growth.hours); i++) {
      const [spread, layer] = [wander(), Math.floor(wander() * 4)];
      extra.push({ x: (0.03 + (i - 5) * 0.618 + spread * 0.03) % 0.97, layer, ...sizes[layer] });
    }
    stops.push(...extra.sort((one, other) => one.layer - other.layer));
  }

  const stone = rgb('#5b6570');
  const shade = rgb('#3a424c');
  for (const stop of stops) {
    const cx = Math.round(stop.x * width);
    const widths = stop.widths.map((w) => Math.max(1, Math.round(w * Math.max(scale, 0.42))));
    let y = ridges[stop.layer][cx] + 1;
    const top = y - widths.reduce((sum, w) => sum + (w > 5 ? 3 : w > 2 ? 2 : 1), 0) - 1;
    const radius = Math.round(stop.light * Math.max(scale, 0.42));
    for (let py = top - radius; py <= top + radius; py++) {
      for (let px = cx - radius; px <= cx + radius; px++) {
        if (px < 0 || py < 0 || px >= width || py >= height) continue;
        const distance = Math.hypot(px - cx, py - top) / radius;
        if (distance < 1 && (1 - distance) ** 2 * 0.9 > threshold(px, py)) put(px, py, mix(get(px, py), lit, 0.13));
      }
    }
    widths.forEach((stoneWidth, index) => {
      const tall = stoneWidth > 5 ? 3 : stoneWidth > 2 ? 2 : 1;
      const left = cx - Math.floor(stoneWidth / 2);
      for (let row = 0; row < tall; row++) {
        y -= 1;
        for (let dx = 0; dx < stoneWidth; dx++) put(left + dx, y, dx > stoneWidth * 0.62 || row === 0 ? shade : stone);
      }
      if (index === widths.length - 1) {
        const glowing = Math.max(1, Math.floor(stoneWidth * 0.8));
        const from = cx - Math.floor(glowing / 2);
        for (let row = 0; row < (stoneWidth > 2 ? 2 : 1); row++) {
          y -= 1;
          for (let dx = 0; dx < glowing; dx++) put(from + dx, y, dx === Math.floor(glowing / 2) ? core : lit);
        }
      }
    });
  }

  return image;
}

const cache = new Map<string, string>();

export function drawArt(seed: string, width: number, height: number, growth?: Growth): HTMLCanvasElement {
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  canvas.getContext('2d')!.putImageData(render(seed, width, height, growth), 0, 0);
  return canvas;
}

/** A data URL for this seed at this size. Results are cached, so lists stay cheap. */
export function artUrl(seed: string, width: number, height: number, growth?: Growth): string {
  // Only what shows is part of the key, so an hour more of play doesn't draw it again.
  const grown = growth ? `${stones(growth.hours)},${forest(growth.mods)},${growth.dragon}` : '';
  const key = `${width}x${height}:${grown}:${seed}`;
  const cached = cache.get(key);
  if (cached) return cached;
  const canvas = drawArt(seed, width, height, growth);
  const url = canvas.toDataURL('image/png');
  cache.set(key, url);
  return url;
}

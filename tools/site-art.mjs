// Draws the website's landscape in apps/site/assets/scene, with the same
// technique as the app's instance artwork (apps/desktop/src/lib/art.ts). The top
// row is one flat color and the bottom row is the page color, so the picture has
// no visible edge, and it repeats sideways without a seam.
// Run it from anywhere: node tools/site-art.mjs [folder]
import { mkdirSync, writeFileSync } from 'node:fs';
import { deflateSync } from 'node:zlib';
import { fileURLToPath } from 'node:url';

const out = process.argv[2] ?? fileURLToPath(new URL('../apps/site/assets/scene/', import.meta.url));

// The first sky color is --sky in styles.css, and the last hill is --page: snow by
// day, and the same hills after dark for the dark mode.
const SKY = ['#16203a', '#1d2947', '#283556', '#384465', '#525573', '#7a6a7c', '#a88079', '#cf9a75', '#ecb878', '#f7d596'];
const DAY = {
  hills: ['#5f6c8a', '#7f8fab', '#a5b4c9', '#cbd6e2', '#f3f6f9'],
  trees: ['#4d5976', '#5a6985', '#5c6e88', '#54687f', '#3f5368'],
  rim: 0.35,
};
const NIGHT = {
  hills: ['#5a658a', '#465277', '#343f62', '#242e4d', '#151c30'],
  trees: ['#4d5976', '#38436a', '#293456', '#1a2340', '#0e1424'],
  rim: 0.14,
};

const BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
const threshold = (x, y) => (BAYER[(y % 4) * 4 + (x % 4)] + 0.5) / 16;
const rgb = (hex) => [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16));
const mix = (a, b, t) => a.map((value, i) => Math.round(value + (b[i] - value) * t));

function generator(state) {
  return () => {
    state = (state + 0x6d2b79f5) | 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function png(width, height, pixels) {
  const raw = Buffer.alloc((width * 3 + 1) * height);
  pixels.forEach((color, i) => raw.set(color, Math.floor(i / width) * (width * 3 + 1) + 1 + (i % width) * 3));
  const table = Array.from({ length: 256 }, (_, n) => {
    for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1;
    return n >>> 0;
  });
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]);
    const sum = body.reduce((c, byte) => table[(c ^ byte) & 255] ^ (c >>> 8), 0xffffffff);
    const block = Buffer.alloc(body.length + 8);
    block.writeUInt32BE(data.length, 0);
    body.copy(block, 4);
    block.writeUInt32BE((sum ^ 0xffffffff) >>> 0, body.length + 4);
    return block;
  };
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header.set([8, 2], 8);
  return Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), chunk('IHDR', header), chunk('IDAT', deflateSync(raw, { level: 9 })), chunk('IEND', Buffer.alloc(0))]);
}

function draw({ seed, width, height, horizon, hills, amplitude, trees, trail }, look) {
  const random = generator(seed);
  const pixels = new Array(width * height);
  const put = (x, y, color) => {
    if (y >= 0 && y < height) pixels[y * width + (((x % width) + width) % width)] = color;
  };
  const get = (x, y) => pixels[y * width + (((x % width) + width) % width)];

  const sky = SKY.map(rgb);
  for (let y = 0; y < height; y++) {
    const position = Math.min(1, y / horizon) ** 1.5 * (sky.length - 1);
    const band = Math.min(sky.length - 2, Math.floor(position));
    const edge = Math.max(0, Math.min(1, (position - band - 0.35) / 0.65));
    for (let x = 0; x < width; x++) put(x, y, sky[edge > threshold(x, y) ? band + 1 : band]);
  }
  for (let i = 0; i < width / 11; i++) {
    const [x, y, color] = [random(), random(), random() > 0.8 ? '#c9d3e6' : '#66749a'];
    // None behind the text on the home page.
    if (x < 0.29 || x > 0.54) put(Math.floor(x * width), 2 + Math.floor(y * horizon * 0.5), rgb(color));
  }

  const lines = hills.map((ground, layer) => {
    const color = rgb(look.hills[layer]);
    const step = layer + 3;
    // Whole numbers of waves, so the left edge meets the right.
    const waves = [2, 5, 9, 16].map((f, i) => ({ f: f + Math.floor(random() * 2), p: random() * 6.283, w: 1 / (i + 1) }));
    const line = Array.from({ length: width }, (_, x) => {
      const snapped = Math.floor(x / step) * step;
      const noise = waves.reduce((sum, wave) => sum + Math.sin((snapped / width) * 6.28318 * wave.f + wave.p) * wave.w, 0) / 1.9;
      return Math.min(height - 1, Math.round(ground + noise * amplitude[layer]));
    });
    for (let x = 0; x < width; x++) {
      for (let y = line[x]; y < height; y++) put(x, y, color);
      if (layer < hills.length - 1) put(x, line[x], mix(color, [255, 255, 255], look.rim));
    }
    const dark = rgb(look.trees[layer]);
    for (let i = 0; i < trees[layer]; i++) {
      const x = Math.floor(random() * width);
      if (trail.some(([at]) => Math.abs(at * width - x) < 14)) continue;
      const tall = Math.round((4 + layer * 1.6) * (0.8 + random() * 0.6));
      for (let row = 0; row < tall; row++) {
        const half = Math.floor((row * (2 + layer * 0.35)) / tall);
        for (let dx = -half; dx <= half; dx++) put(x + dx, line[x] - tall + row + 1, row % 3 === 2 && dx === -half ? color : dark);
      }
    }
    return line;
  });

  const lit = rgb('#ffb24d');
  for (const [at, layer, widths, light] of trail) {
    const cx = Math.round(at * width);
    let y = lines[layer][cx] + 2;
    const tallOf = (w) => (w > 5 ? 3 : w > 2 ? 2 : 1);
    const top = y - widths.reduce((sum, w) => sum + tallOf(w), 0) - 1;
    for (let py = top - light; py <= top + light; py++) {
      for (let px = cx - light; px <= cx + light; px++) {
        const distance = Math.hypot(px - cx, py - top) / light;
        if (py >= 0 && py < height && distance < 1 && (1 - distance) ** 1.6 > threshold(px, py)) put(px, py, mix(get(px, py), lit, 0.3));
      }
    }
    widths.forEach((stone, index) => {
      const left = cx - Math.floor(stone / 2);
      for (let row = 0; row < tallOf(stone); row++) {
        y -= 1;
        for (let dx = 0; dx < stone; dx++) put(left + dx, y, rgb(dx > stone * 0.62 || row === 0 ? '#3a4353' : '#5d6878'));
      }
      if (index < widths.length - 1) return;
      for (let row = 0; row < (stone > 2 ? 2 : 1); row++) {
        y -= 1;
        for (let dx = 0; dx < stone; dx++) put(left + dx, y, dx === Math.floor(stone / 2) ? rgb('#fff1d6') : lit);
      }
    });
  }
  return png(width, height, pixels);
}

mkdirSync(out, { recursive: true });
const save = (name, scene) => {
  for (const [file, look] of [[name, DAY], [`${name}-dark`, NIGHT]]) writeFileSync(`${out}/${file}.png`, draw(scene, look));
};

save('wide', {
  seed: 41, width: 960, height: 200, horizon: 122,
  hills: [112, 128, 145, 163, 184], amplitude: [13, 11, 9, 8, 6], trees: [0, 40, 60, 46, 26],
  trail: [[0.557, 1, [5, 3, 2], 9], [0.592, 2, [7, 5, 3], 13], [0.635, 3, [9, 7, 5, 3], 18], [0.69, 4, [13, 10, 7, 4], 25]],
});
save('low', {
  seed: 77, width: 960, height: 92, horizon: 60,
  hills: [56, 63, 70, 77, 85], amplitude: [7, 6, 5, 4, 3], trees: [0, 40, 56, 40, 20],
  trail: [[0.625, 2, [5, 3, 2], 8], [0.66, 3, [7, 5, 3], 12]],
});

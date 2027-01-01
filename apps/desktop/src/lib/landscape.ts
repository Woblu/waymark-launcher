// An instance's landscape as a picture to keep or show someone.

import type { LibraryEntry } from './api';
import { drawArt } from './art';
import type { Growth } from './art';
import { loaderName, playtime } from './format';

export function growthOf(entry: LibraryEntry): Growth {
  return { hours: entry.playtimeSecs / 3600, mods: entry.mods, dragon: entry.beatDragon ?? false };
}

const ART = { width: 480, height: 270 };
/** Whole steps, so every pixel stays square: 1920 by 1080. */
const SCALE = 4;

/** Draws the landscape big, with the instance's name in the corner if `named`. */
export async function drawLandscape(entry: LibraryEntry, named: boolean): Promise<HTMLCanvasElement> {
  const canvas = document.createElement('canvas');
  canvas.width = ART.width * SCALE;
  canvas.height = ART.height * SCALE;
  const context = canvas.getContext('2d')!;
  context.imageSmoothingEnabled = false;
  context.drawImage(drawArt(entry.name, ART.width, ART.height, growthOf(entry)), 0, 0, canvas.width, canvas.height);
  if (!named) return canvas;

  const family = getComputedStyle(document.body).fontFamily;
  await document.fonts.load(`700 88px ${family}`).catch(() => {});
  const left = 72;
  const room = canvas.width - left * 2;
  context.textBaseline = 'alphabetic';
  context.shadowColor = 'rgb(0 0 0 / 0.6)';
  context.shadowBlur = 18;
  let size = 88;
  do context.font = `700 ${size}px ${family}`;
  while (context.measureText(entry.name).width > room && (size -= 6) > 30);
  context.fillStyle = '#f2ede3';
  context.fillText(entry.name, left, canvas.height - 128, room);
  context.font = `500 38px ${family}`;
  context.fillStyle = '#c3ccd6';
  const facts = [`${loaderName(entry.loader.kind)} ${entry.minecraft}`, ...(entry.playtimeSecs >= 60 ? [playtime(entry.playtimeSecs)] : [])];
  context.fillText(facts.join('   '), left, canvas.height - 68, room);
  return canvas;
}

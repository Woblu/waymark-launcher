// Dates and numbers are written the way the app's language writes them, not the
// computer's, so a German interface on an English Windows still reads 1.234,5.

import { currentLocale } from './i18n';

const MINUTE = 60;
const HOUR = 3600;
const DAY = 86400;

let relativeFormat: Intl.RelativeTimeFormat | null = null;

/** `3 days ago` in English, `hace 3 días` in Spanish, with each language's own plurals. */
function ago(count: number, unit: Intl.RelativeTimeFormatUnit): string {
  try {
    relativeFormat ??= new Intl.RelativeTimeFormat(currentLocale(), { numeric: 'always' });
    return relativeFormat.format(-count, unit);
  } catch {
    return `${count} ${unit}${count === 1 ? '' : 's'} ago`;
  }
}

export function timeAgo(date: string | null | undefined): string {
  if (!date) return 'never';
  const seconds = (Date.now() - new Date(date).getTime()) / 1000;
  if (seconds < 60) return 'just now';
  if (seconds < HOUR) return ago(Math.floor(seconds / MINUTE), 'minute');
  if (seconds < DAY) return ago(Math.floor(seconds / HOUR), 'hour');
  if (seconds < DAY * 30) return ago(Math.floor(seconds / DAY), 'day');
  return day(date);
}

/** A number with the app language's separators, like 1,234 or 1 234. */
export function number(value: number, digits?: number): string {
  const options = digits === undefined ? {} : { minimumFractionDigits: digits, maximumFractionDigits: digits };
  try {
    return value.toLocaleString(currentLocale(), options);
  } catch {
    return digits === undefined ? String(value) : value.toFixed(digits);
  }
}

/** `December 2026`, for headings. */
export function month(time: number): string {
  try {
    return new Intl.DateTimeFormat(currentLocale(), { month: 'long', year: 'numeric' }).format(time);
  } catch {
    return new Date(time).toDateString().slice(4, 7);
  }
}

export function playtime(seconds: number): string {
  if (seconds < HOUR) return `${number(Math.round(seconds / MINUTE))} min played`;
  return `${number(seconds / HOUR, seconds < 10 * HOUR ? 1 : 0)} hours played`;
}

/** How long a download still takes, in rough steps so it doesn't flicker. */
export function timeLeft(seconds: number): string {
  if (seconds < 10) return 'A few seconds left';
  if (seconds < MINUTE) return `${number(Math.ceil(seconds / 10) * 10)} seconds left`;
  if (seconds < HOUR) return `${number(Math.ceil(seconds / MINUTE))} min left`;
  return `${number(seconds / HOUR, 1)} hours left`;
}

export function bytes(size: number): string {
  if (size < 1024) return `${number(size)} B`;
  if (size < 1048576) return `${number(size / 1024, 0)} KB`;
  if (size < 1073741824) return `${number(size / 1048576, 1)} MB`;
  return `${number(size / 1073741824, 2)} GB`;
}

export function count(value: number): string {
  if (value < 1000) return String(value);
  if (value < 1e6) return `${(value / 1000).toFixed(value < 1e4 ? 1 : 0)}K`;
  return `${(value / 1e6).toFixed(value < 1e7 ? 1 : 0)}M`;
}

export function loaderName(kind: string): string {
  const names: Record<string, string> = {
    vanilla: 'Vanilla',
    fabric: 'Fabric',
    quilt: 'Quilt',
    forge: 'Forge',
    neoforge: 'NeoForge',
    legacyfabric: 'Legacy Fabric',
    'legacy-fabric': 'Legacy Fabric',
    babric: 'Babric',
    ornithe: 'Ornithe',
    liteloader: 'LiteLoader',
    rift: 'Rift',
    cleanroom: 'Cleanroom',
  };
  return names[kind] ?? titleCase(kind);
}

/** The loaders whose mods run on this one. */
export function acceptedLoaders(kind: string): string[] {
  if (kind === 'quilt') return ['quilt', 'fabric'];
  if (kind === 'cleanroom') return ['cleanroom', 'forge'];
  return [kind];
}

export function day(date: string): string {
  return new Date(date).toLocaleDateString(currentLocale(), { month: 'short', day: 'numeric', year: 'numeric' });
}

/** A date with its time, like `Nov 4, 2026, 9:41 PM`. */
export function dateTime(date: string): string {
  return new Date(date).toLocaleString(currentLocale(), { dateStyle: 'medium', timeStyle: 'short' });
}

export function titleCase(slug: string): string {
  return slug.replace(/[-_]/g, ' ').replace(/^./, (first) => first.toUpperCase());
}

const RELEASE = /^\d+\.\d+(\.\d+)?$/;

function parts(version: string): number[] {
  return version.split('.').map(Number);
}

function newestFirst(a: string, b: string): number {
  const [x, y] = [parts(a), parts(b)];
  return y[0] - x[0] || y[1] - x[1] || (y[2] ?? 0) - (x[2] ?? 0);
}

/** Full releases, newest first. Minecraft moved from 1.21 to year numbers like 26.3. */
export function sortMinecraft(versions: string[]): string[] {
  return versions.filter((version) => RELEASE.test(version)).sort(newestFirst);
}

/** Collapses a long list into something like `1.16 to 1.21, 26.1 to 26.3`. */
export function minecraftRange(versions: string[]): string {
  const releases = sortMinecraft(versions).reverse();
  if (!releases.length) return versions.length ? `${versions.length} snapshots` : 'Unknown';
  const lines = [...new Set(releases.map((version) => parts(version).slice(0, 2).join('.')))];
  if (versions.length <= 2) return releases.join(', ');
  const spans: [string, string][] = [];
  for (const line of lines) {
    const last = spans.at(-1);
    const [major, minor] = parts(line);
    if (last && parts(last[1])[0] === major && parts(last[1])[1] + 1 === minor) last[1] = line;
    else spans.push([line, line]);
  }
  return spans.map(([from, to]) => (from === to ? from : `${from} to ${to}`)).join(', ');
}

/** Whether the game can go straight into a world. Matches `supports_quick_play` in the core. */
export function opensWorlds(minecraft: string): boolean {
  const [major, minor] = minecraft.split(/[.w-]/).map(Number);
  return major === 1 ? minor >= 20 : major >= 23;
}

/** Modrinth's client and server support, in words. */
export function environment(client?: string | null, server?: string | null): string | null {
  const known = ['required', 'optional', 'unsupported'];
  if (!client || !server || !known.includes(client) || !known.includes(server)) return null;
  if (server === 'unsupported') return client === 'unsupported' ? null : 'Client only';
  if (client === 'unsupported') return 'Server only';
  if (client === 'required' && server === 'required') return 'Client and server';
  if (client === 'required') return 'Client, optional on server';
  if (server === 'required') return 'Server, optional on client';
  return 'Client or server';
}

import type { ContentKind, LoaderKind } from './api';

/** Everything Discover can narrow a search to, besides the words. */
export interface Filters {
  /** Any of these versions, and any of these loaders. */
  versions: string[];
  loaders: LoaderKind[];
  /** All of these categories, and none of the excluded ones. */
  categories: string[];
  excluded: string[];
  side: '' | 'client' | 'server';
  openSource: boolean;
}

export const noFilters = (): Filters => ({ versions: [], loaders: [], categories: [], excluded: [], side: '', openSource: false });

/** What was chosen for each kind of content, so it's still there after opening a project and coming back. */
export const lastFilters = new Map<ContentKind, Filters>();

/** Newest first, with a line's snapshots left out unless they're asked for. */
export function versionList(all: { id: string; kind: string }[], snapshots: boolean, find: string): string[] {
  const words = find.trim().toLowerCase();
  return all.filter((version) => (snapshots ? version.kind === 'release' || version.kind === 'snapshot' : version.kind === 'release') && (!words || version.id.toLowerCase().includes(words))).map((version) => version.id);
}

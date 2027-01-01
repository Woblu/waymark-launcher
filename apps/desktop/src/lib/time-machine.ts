// The time machine's stops: one version for every year there's been a Minecraft, and
// what that year was about.

import type { GameVersion } from './api';
import type { Growth } from './art';

export interface Stop {
  year: number;
  /** Missing for years newer than this list, which show their latest release. */
  version?: string;
  about: string;
}

export const FIRST_YEAR = 2009;

const STOPS: Record<number, [version: string, about: string]> = {
  2009: ['rd-132211', 'The first build there is, from May 2009. Grass and stone, and nothing to do but dig and build.'],
  2010: ['a1.2.6', 'The end of Alpha. The Nether and biomes had just arrived.'],
  2011: ['b1.7.3', 'Pistons were new. The last version before hunger and sprinting.'],
  2012: ['1.4.7', 'The Pretty Scary Update, with the wither, witches, anvils and beacons.'],
  2013: ['1.6.4', 'The Horse Update. Carpets, leads and name tags came along too.'],
  2014: ['1.8', 'The Bountiful Update, with ocean monuments, slime blocks and rabbits.'],
  2015: ['1.8.9', 'The version many PvP players never left.'],
  2016: ['1.9.4', 'The Combat Update, with shields, elytra and End cities.'],
  2017: ['1.12.2', 'The World of Color Update, and years of modpacks built on it.'],
  2018: ['1.13.2', 'The Update Aquatic, with tridents, dolphins and shipwrecks.'],
  2019: ['1.14.4', 'Village and Pillage, with new villages, raids and pandas.'],
  2020: ['1.16.4', 'The Nether Update, with netherite, piglins and four new biomes.'],
  2021: ['1.18.1', 'Caves and Cliffs, with taller mountains and much deeper caves.'],
  2022: ['1.19.2', 'The Wild Update, with the warden, ancient cities and frogs.'],
  2023: ['1.20.1', 'Trails and Tales, with cherry groves, camels and archaeology.'],
  2024: ['1.21.1', 'Tricky Trials, with trial chambers, the breeze and the mace.'],
  2025: ['1.21.8', 'Chase the Skies, with the happy ghast to fly around on.'],
};

const yearOf = (version: GameVersion) => Number(version.released.slice(0, 4));

/** Every year up to the newest version's, oldest first. */
export function stops(versions: GameVersion[]): Stop[] {
  const last = Math.max(FIRST_YEAR, ...Object.keys(STOPS).map(Number), ...versions.map(yearOf));
  return Array.from({ length: last - FIRST_YEAR + 1 }, (_, index) => {
    const year = FIRST_YEAR + index;
    const [version, about] = STOPS[year] ?? [undefined, 'The newest there is.'];
    return { year, version, about };
  });
}

/** What came out in a year, newest first. */
export function during(versions: GameVersion[], year: number, snapshots: boolean): GameVersion[] {
  return versions.filter((version) => yearOf(version) === year && (snapshots || version.era !== 'snapshot'));
}

/** The version a stop goes to. */
export function featured(stop: Stop, versions: GameVersion[]): GameVersion | undefined {
  return versions.find((version) => version.id === stop.version) ?? versions.find((version) => version.era === 'release' && yearOf(version) === stop.year);
}

const ERA_IDS: Record<string, [string, RegExp]> = {
  preclassic: ['Pre-Classic', /^$/],
  beta: ['Beta', /^b/],
  alpha: ['Alpha', /^a/],
  infdev: ['Infdev', /^inf-/],
  indev: ['Indev', /^in-/],
  classic: ['Classic', /^c/],
};

/** `b1.7.3` the way people say it, `Beta 1.7.3`. */
export function versionName(version: GameVersion): string {
  const [era, prefix] = ERA_IDS[version.era] ?? ['Minecraft', /^$/];
  return `${era} ${version.id.replace(prefix, '')}`;
}

/** The scene for a year: bare hills in 2009, and more of everything each year since. */
export function sceneOf(year: number): Growth {
  const age = year - FIRST_YEAR;
  return { hours: age ? 3 + age * 5 : 0, mods: age * 14, dragon: age > 1 && year % 3 === 0 };
}

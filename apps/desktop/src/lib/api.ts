// Typed access to the Rust side. Outside Tauri (a plain browser during design
// work) calls go to sample data instead, so the UI can be built and
// screenshotted without a backend.

import { convertFileSrc, invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export type LoaderKind = 'vanilla' | 'fabric' | 'quilt' | 'forge' | 'neoforge' | 'legacyfabric' | 'babric' | 'ornithe' | 'liteloader' | 'rift' | 'cleanroom';
export type ContentSource = 'modrinth' | 'curseforge' | 'ftb' | 'atlauncher' | 'technic';
export type ContentKind = 'mod' | 'modpack' | 'resourcepack' | 'shader' | 'datapack';
/** An update that went back: `version` is the one that didn't work, `back` the one it's on again. */
export interface PutBack { name: string; version: string | null; back: string | null }
export type StartCheck =
  | { result: 'passed' | 'unclear' | 'skipped' }
  | { result: 'undone' | 'failed' | 'alreadyBroken'; reason: string }
  | { result: 'kept'; reason: string; undone: PutBack[]; kept: number };
/** What Play runs, with the access token and the user folder left out. */
export type LaunchCommand = { wrapper: string[]; java: string; args: string[]; env: [string, string][]; folder: string };
/** A new instance from a pack, with any program files it carried itself instead of naming on a mod site. */
export interface PackResult { instance: LibraryEntry; manual: ManualFile[]; unverified: string[] }
export interface LauncherDiagnostics { folder: string; lastCrash: string | null }
export type GameVersion = { id: string; kind: string; era: string; released: string };

export interface Loader { kind: LoaderKind; version?: string }

export interface LibraryEntry {
  id: string;
  name: string;
  minecraft: string;
  loader: Loader;
  versionId: string;
  createdAt: string;
  lastPlayed?: string;
  playtimeSecs: number;
  /** Someone beat the ender dragon in one of its worlds. */
  beatDragon?: boolean;
  memoryMb?: number;
  jvmArgs?: string[];
  javaPath?: string;
  icon?: string;
  pack?: string;
  /** The shared instance it belongs to. An owner's names the Waymark account it's shared from. */
  sharing?: { id: string; role: 'owner' | 'member'; account: string | null } | null;
  shared?: string[];
  group?: string;
  /** Keeps its own game settings while the others share theirs. */
  keepsOwnSettings?: boolean;
  /** Whether LegacyFix is on. Only Mojang's releases from 1.0 to 1.5.2 without a loader have this. */
  legacyFixes?: boolean;
  /** The listed server this instance was made to join. */
  server?: { project: string; name: string; address: string } | null;
  width?: number;
  height?: number;
  fullscreen?: boolean;
  env?: [string, string][];
  preLaunch?: string;
  wrapper?: string;
  postExit?: string;
  sandbox?: SandboxSettings;
  mods: number;
  waymarks: number;
  lastWaymark: string | null;
  running: boolean;
  packProject?: string | null;
  /** Made to try a mod in, and gone again unless the player keeps it. */
  trying?: Trying | null;
}

export interface Trying {
  source: ContentSource;
  project: string;
  title: string;
  icon?: string | null;
  /** The player's own instance the mod can go into afterwards. */
  instance?: string | null;
}

export type Origin = { kind: 'manual' } | { kind: 'pack'; name: string } | { kind: 'dependency'; of: string[] };

export interface LockedMod {
  name: string;
  file: string;
  hash: string;
  size: number;
  enabled: boolean;
  origin: Origin;
  side: 'both' | 'client' | 'server';
  version?: string;
  icon?: string;
  group?: string;
  tags?: string[];
  source: { kind: 'modrinth'; project: string } | { kind: 'curseforge'; project: number } | { kind: 'manual'; project?: undefined };
}

export type WaymarkKind = 'created' | 'manual' | 'install' | 'remove' | 'update' | 'launch' | 'import' | 'return' | 'automatic';

export interface Waymark {
  id: string;
  at: string;
  label: string;
  kind: WaymarkKind;
  added: string[];
  removed: string[];
  changed: string[];
  files: number;
  mods: number;
  bytes: number;
}

export interface Pending { added: string[]; removed: string[]; changed: string[] }

export interface ContentHit {
  source: ContentSource;
  id: string;
  slug: string;
  title: string;
  summary: string;
  author: string;
  downloads: number;
  icon: string | null;
  banner: string | null;
  kind: ContentKind;
  categories: string[];
}

export interface ContentPage { hits: ContentHit[]; total: number }

export type Sort = 'relevance' | 'downloads' | 'follows' | 'newest' | 'updated';

export interface SearchQuery {
  text: string;
  kind: ContentKind;
  /** Any of these. */
  versions?: string[];
  loaders?: LoaderKind[];
  sort?: Sort;
  /** All of these. */
  categories?: string[];
  /** The rest only work on Modrinth: none of these categories, one side only, open source, and projects to leave out. */
  excluded?: string[];
  side?: 'client' | 'server';
  openSource?: boolean;
  hidden?: string[];
  offset: number;
  limit: number;
}

export interface SearchCategory { id: string; name: string; group: string }

export interface Link { label: string; url: string }
export interface Shot { url: string; full: string; title?: string | null; description?: string | null }
export interface Creator { name: string; role?: string | null; avatar?: string | null; url?: string | null }

export interface ProjectPage {
  source: ContentSource;
  id: string;
  slug: string;
  kind: ContentKind;
  title: string;
  summary: string;
  body: string;
  format: 'markdown' | 'html';
  icon?: string | null;
  downloads: number;
  followers: number;
  published?: string | null;
  updated?: string | null;
  categories: string[];
  loaders: string[];
  gameVersions: string[];
  client?: string | null;
  server?: string | null;
  license?: Link | null;
  links: Link[];
  gallery: Shot[];
  creators: Creator[];
  page: string;
}

export interface VersionRow {
  id: string;
  name: string;
  number: string;
  channel: string;
  published: string;
  downloads: number;
  loaders: string[];
  gameVersions: string[];
  file: string;
  size: number;
  available: boolean;
}

export interface VersionList { versions: VersionRow[]; total: number }
export interface VersionFilter { minecraft?: string; loader?: string; offset: number }
export interface Needed { source: ContentSource; id: string; title: string; icon?: string | null }
export interface Fit { version: string; requires: Needed[] }

export interface LocalMod {
  name: string;
  version?: string | null;
  description?: string | null;
  authors: string[];
  license?: string | null;
  links: Link[];
  file: string;
  size: number;
  icon?: string | null;
}

export type InstalledPage =
  | { kind: 'store'; source: ContentSource; project: string }
  | { kind: 'namesake'; source: ContentSource; project: string; file: string; version?: string }
  | ({ kind: 'local' } & LocalMod);

export interface ProjectPreview { title: string; icon?: string | null; summary?: string }

/** A page to open: a store project, or a mod file in an instance. */
export type ProjectTarget =
  | { source: ContentSource; id: string; kind?: ContentKind; instance?: string; preview?: ProjectPreview }
  | { hash: string; instance: string; preview?: ProjectPreview };

export type SkinVariant = 'classic' | 'slim';
/** `texture` is Mojang's address for the skin, once it has been worn from the library. */
export interface SavedSkin { id: string; name: string; variant: SkinVariant; texture?: string }
export interface DefaultSkin { name: string; variant: SkinVariant; url: string }
export interface SkinLibrary { saved: SavedSkin[]; defaults: DefaultSkin[] }
export type Wear = { kind: 'saved'; id: string } | { kind: 'default'; url: string; variant: SkinVariant };

export interface SkinProfile {
  name: string;
  skins: { url: string; variant: string; state: string }[];
  capes: Cape[];
}

export interface Cape {
  id: string;
  url: string;
  alias?: string | null;
  state: string;
  /** The made cape the game on this computer shows in its place, by id, if there is one. */
  showing?: string | null;
}

/** A cape the player made from a picture. Its PNG is `localImage(\`cape/${id}.png\`)`. */
export interface MadeCape {
  id: string;
  name: string;
}

export type Join = { kind: 'world'; folder: string } | { kind: 'server'; address: string };

export interface World {
  folder: string;
  name: string;
  lastPlayed?: number | null;
  mode: string;
  version?: string | null;
  hasIcon: boolean;
}

export interface Worlds { worlds: World[]; canJoin: boolean }
export interface RecentWorld extends World { instance: string; instanceName: string }
export interface SavedServer { index: number; name: string; address: string; icon?: string | null }

export interface ServerStatus {
  online: boolean;
  players?: number | null;
  capacity?: number | null;
  version?: string | null;
  motd: string;
  latencyMs?: number | null;
  icon?: string | null;
}

export interface Trashed { id: string; kind: 'instance' | 'world' | 'screenshot' | 'backup'; name: string; instance: string; folder: string; at: string }

/** A zipped world: `automatic` ones the launcher took before playing with changed mods, `other` ones the game made. */
export interface WorldBackup { file: string; folder: string; name: string; at: number; size: number; kind: 'automatic' | 'manual' | 'other' }
/** `replaced` is the world that was in the way, now in Recently deleted. */
export interface RestoredBackup { name: string; replaced: Trashed | null }

export interface ModUpdate {
  kind: ContentKind;
  hash: string;
  name: string;
  source: ContentSource;
  project: string;
  current?: string;
  latest: string;
  held: boolean;
  /** The game didn't start with this version, so it went back. */
  failed: boolean;
}

export interface UpdatePick { hash: string; version?: string }
export interface PackExport { linked: number; bundled: string[] }
export interface LogFile { path: string; size: number; modified: number }

export interface ShareCode { code: string; leftOut: string[] }
export interface HostStatus { friends?: { address: string; internet: boolean } | null; ready: boolean; eulaAccepted: boolean; running: boolean; address?: string | null; port: number }

export interface ManualFile { name: string; page: string; file: string; size: number; sha1?: string | null; project: number; fileId: number }

export interface LaunchOptions {
  width?: number | null;
  height?: number | null;
  fullscreen?: boolean;
  env?: [string, string][];
  preLaunch?: string | null;
  wrapper?: string | null;
  postExit?: string | null;
  /** Its own sandbox choices, or none to follow Settings. */
  sandbox?: SandboxSettings | null;
}

/** When mods are kept away from the rest of the computer, and what they can use anyway. */
export interface SandboxSettings {
  mode: 'never' | 'unknown' | 'always';
  network: boolean;
  downloads: boolean;
  documents: boolean;
  folders: string[];
}

export interface Account { uuid: string; name: string; ownsGame: boolean; verifiedAt: string; skinUrl?: string; skinSlim?: boolean; active: boolean }

export interface DeviceLogin { userCode: string; verificationUri: string; expiresIn: number }

export interface ExternalInstance {
  launcher: 'official' | 'prism' | 'multimc' | 'curseforge' | 'modrinth' | 'atlauncher' | 'gdlauncher';
  name: string;
  gameDir: string;
  /** A version, or `latest-release` or `latest-snapshot` for the Minecraft Launcher's own. */
  minecraft: string;
  loader: Loader;
  lastPlayed?: string;
  playtimeSecs?: number;
  /** The Waymark instance already imported from this one. */
  importedAs?: string;
}

/** `system`, `dark`, `light`, or the id of a built-in or custom theme. */
export type Theme = string;

export interface CustomTheme {
  id: string;
  name: string;
  base: string;
  accent: string;
}

export interface Settings {
  memoryMb: number;
  releaseDelayHours: number;
  showSnapshots: boolean;
  closeWhilePlaying: boolean;
  theme: Theme;
  customThemes: CustomTheme[];
  language: string;
  autoUpdate: boolean;
  betaUpdates: boolean;
  checkUpdates: boolean;
  /** Zips the latest worlds the first time an instance is played after its mods change. */
  backUpWorlds: boolean;
  /** Starter mods by Minecraft version, with `*` for every version. */
  starters: Record<string, Starter[]>;
  /** Game options follow the player between instances. */
  shareSettings: boolean;
  shareServers: boolean;
  /** Options the player chose to share (true) or keep apart (false). */
  sharedChoices: Record<string, boolean>;
  /** Shows the instance being played on the player's Discord profile. */
  discordPresence: boolean;
  sandbox: SandboxSettings;
}

/** A project added to each new instance on a version. */
export interface Starter { source: ContentSource; project: string; kind: ContentKind; title: string; icon?: string | null }
/** A starter left out. Without a reason, it had no version for that instance. */
export interface SkippedStarter { title: string; reason: string | null }
export interface StarterResult { added: string[]; skipped: SkippedStarter[] }

/** A preset to set up: its projects, and for speedrunning which kind of run. */
export interface PresetRequest { name: string; minecraft: string; loader: LoaderKind; items: Starter[]; speedrun: 'rsg' | 'ssg' | null }
export interface PresetResult { instance: LibraryEntry; added: string[]; skipped: SkippedStarter[] }

export type ServerSort = 'popular' | 'followed' | 'newest' | 'updated';
export type ServerKind = 'vanilla' | 'modded';
export interface ServerQuery { text: string; sort: ServerSort; kind?: ServerKind; categories?: string[]; region?: string; language?: string; offset: number; limit: number }
export type ServerContent =
  | { kind: 'vanilla'; versions: string[]; recommended: string | null }
  | { kind: 'modpack'; project: string; version: string; name: string | null; icon: string | null; minecraft: string | null; loader: LoaderKind | null };
export interface PublicServer {
  id: string;
  slug: string;
  name: string;
  summary: string;
  icon: string | null;
  banner: string | null;
  address: string;
  content: ServerContent;
  online: boolean;
  players: number | null;
  capacity: number | null;
  versionName: string | null;
  region: string | null;
  languages: string[];
  categories: string[];
  plays: number | null;
}
export interface ServerPage { servers: PublicServer[]; total: number }
export interface ServerDetails extends PublicServer {
  description: string;
  gallery: string[];
  links: { label: string; url: string }[];
  followers: number;
  page: string;
  instance: string | null;
}
export interface ServerInstance { instance: LibraryEntry; address: string; created: boolean; updated: boolean; manual: ManualFile[]; unverified: string[] }
export interface KeptServer { id: string; name: string; address: string; icon?: string | null }
export interface KnownServer { name: string; address: string; icon: string | null; instances: { id: string; name: string; minecraft: string }[] }

export interface SharedOption { key: string; value: string; shared: boolean }
/** One line of options.txt. `shared` means a change reaches every instance that shares its settings. */
export type GameOption = SharedOption;
export interface GameOptions { options: GameOption[]; legacy: boolean }
export interface OptionNames { words: Record<string, string>; languages: [string, string][] }
export interface SharedSet { family: 'modern' | 'legacy'; label: string; from: string | null; options: SharedOption[] }
export interface SharedSettings { sets: SharedSet[]; serversFrom: string | null }

export interface UpdateStatus { current: string; ready: string | null }

export interface Friend { id: string; username: string; hosting?: { title: string; address: string } | null; online: boolean; lastSeen: string | null; playing: string | null }
export interface OtherPlayer { id: string; username: string }
export interface SharedByFriend { id: string; name: string; from: string; at: string }
export interface FriendOverview {
  username: string;
  showStatus: boolean;
  friends: Friend[];
  incoming: OtherPlayer[];
  outgoing: OtherPlayer[];
  blocked: OtherPlayer[];
  shares: SharedByFriend[];
}

/** A shared instance the player owns. */
export interface OwnedShare { id: string; name: string; revision: number; updatedAt: string; members: SharedMember[] }
export interface SharedMember { id: string; username: string; joined: boolean }
/** One that's shared with the player, or only offered to them until it's accepted. */
export interface JoinedShare { id: string; name: string; owner: string; ownerId: string; minecraft: string; loader: string; revision: number; updatedAt: string; accepted: boolean }
export interface SharedOverview { owned: OwnedShare[]; joined: JoinedShare[] }
export interface InviteCode { code: string; expiresAt: string }
/** `unknown` is a program file that isn't on a store. */
export interface SharedChange { change: 'added' | 'updated' | 'removed'; name: string; from: string | null; to: string | null; unknown: boolean }
export interface SharedPreview { id: string; name: string; owner: string; minecraft: string; loader: Loader; revision: number; changes: SharedChange[]; configs: number; unknown: string[] }
export interface SharedConfig { path: string; size: number; shared: boolean; changed: boolean }
export interface SendPreview { first: boolean; changes: SharedChange[]; configs: SharedConfig[]; custom: string[] }

export interface Screenshot { instance: string; instanceName: string; file: string; size: number; modified: number }

export interface PackUpdate { name: string; current: string; latest: string }

export interface PackUpdateReport {
  version: string;
  added: number;
  updated: number;
  removed: number;
  kept: string[];
  stayedRemoved: string[];
  minecraftChanged: boolean;
  manual: ManualFile[];
  /** Program files this version carries itself that the last one didn't. */
  unverified: string[];
}

export interface ServerExport { folder: string; mods: number; skipped: string[] }

/** A mod a crash points at. `previous` is the version to go back to, if it's still around. */
export interface CrashMod { hash: string; name: string; icon: string | null; version: string | null; previous: string | null }

export type CrashSearch =
  | { result: 'found'; mods: CrashMod[]; needingThem: CrashMod[]; switchedOff: boolean }
  | { result: 'notAMod'; reason: string }
  | { result: 'startsFine' | 'unclear' | 'cancelled' | 'unavailable' };

/** What a pack file holds, read before installing it. */
export interface PackPreview { name: string; minecraft: string; loader: Loader; linked: number; unverified: string[] }

export type Fix =
  | { kind: 'useJava'; major: number }
  | { kind: 'raiseMemory' }
  | { kind: 'updateDrivers' }
  | { kind: 'installMod'; id: string }
  | { kind: 'removeDuplicate'; id: string }
  | { kind: 'lookAtMods' };

export interface Finding { title: string; detail: string; suspects: string[]; fix: Fix }
export interface CrashReport { findings: Finding[]; mods: CrashMod[]; canSearch: boolean; reportFile: string | null }

/** Work that's under way. `done` counts bytes while `downloading`, which is when it can pause. */
export interface TaskView { id: string; title: string; done: number; total: number; detail: string; downloading: boolean; paused: boolean }

/** What a check of every file found. `lost` are damaged files no store still has. */
export interface RepairReport { checked: number; game: number; content: string[]; lost: string[] }

export type CoreEvent =
  | { type: 'taskStarted'; id: string; title: string }
  | { type: 'taskProgress'; id: string; done: number; total: number; detail: string; downloading: boolean }
  | { type: 'taskFinished'; id: string }
  | { type: 'taskFailed'; id: string; message: string }
  | { type: 'taskCancelled'; id: string }
  | { type: 'gameStarted'; instance: string; pid: number }
  | { type: 'gameExited'; instance: string; code: number | null; playedSecs: number; crash: CrashReport | null }
  | { type: 'serverStopped'; instance: string }
  | { type: 'backupFailed'; instance: string; world: string; message: string };

export interface LogBatch { instance: string; lines: { text: string; error: boolean }[] }

export interface ApiError { code: string; message: string }

export const inTauri = '__TAURI_INTERNALS__' in window;

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (inTauri) return invoke<T>(command, args);
  const { mockCall } = await import('./mock');
  return mockCall(command, args) as T;
}

export const api = {
  library: () => call<LibraryEntry[]>('library'),
  minecraftVersions: () => call<{ latest: string; versions: GameVersion[] }>('minecraft_versions'),
  loaderVersions: (kind: LoaderKind, minecraft: string) =>
    call<{ version: string; stable: boolean }[]>('loader_versions', { kind, minecraft }),
  createInstance: (request: { name: string; minecraft: string; loader: LoaderKind }) => call<LibraryEntry>('create_instance', { request }),
  updateInstance: (id: string, patch: Record<string, unknown>) => call<LibraryEntry>('update_instance', { id, patch }),
  tryMod: (wanted: Trying) => call<LibraryEntry>('try_mod', { wanted }),
  addTried: (id: string, to: string) => call<Waymark | null>('add_tried', { id, to }),
  keepTry: (id: string) => call<LibraryEntry>('keep_try', { id }),
  tossTry: (id: string) => call<Trashed>('toss_try', { id }),
  deleteInstance: (id: string) => call<Trashed>('delete_instance', { id }),
  gameDirectory: (id: string) => call<string>('game_directory', { id }),
  content: (id: string, kind: ContentKind) => call<LockedMod[]>('instance_content', { id, kind }),
  installedProjects: (id: string) => call<string[]>('installed_projects', { id }),
  setContentEnabled: (id: string, kind: ContentKind, hash: string, enabled: boolean, world?: string) =>
    call<LockedMod[]>('set_content_enabled', { id, kind, hash, enabled, world }),
  removeContent: (id: string, kind: ContentKind, hashes: string[], world?: string) => call<Waymark | null>('remove_content', { id, kind, hashes, world }),
  setModsEnabled: (id: string, hashes: string[], enabled: boolean) => call<LockedMod[]>('set_mods_enabled', { id, hashes, enabled }),
  setModsGroup: (id: string, hashes: string[], group: string | null) => call<LockedMod[]>('set_mods_group', { id, hashes, group }),
  toggleModsTag: (id: string, hashes: string[], tag: string) => call<LockedMod[]>('toggle_mods_tag', { id, hashes, tag }),
  identifyContent: (id: string, kind: ContentKind) => call<LockedMod[] | null>('identify_content', { id, kind }),
  checkPackUpdate: (id: string) => call<PackUpdate | null>('check_pack_update', { id }),
  updatePack: (id: string) => call<PackUpdateReport>('update_pack', { id }),
  checkStart: (id: string) => call<StartCheck>('check_start', { id }),
  launchCommand: (id: string) => call<LaunchCommand>('launch_command', { id }),
  setFolderShared: (id: string, folder: string, shared: boolean) => call<LibraryEntry>('set_folder_shared', { id, folder, shared }),
  setLegacyFixes: (id: string, on: boolean) => call<LibraryEntry>('set_legacy_fixes', { id, on }),
  presetVersions: (loader: LoaderKind, projects: string[]) => call<string[]>('preset_versions', { loader, projects }),
  installPreset: (request: PresetRequest) => call<PresetResult>('install_preset', { request }),
  copySettings: (from: string, to: string) => call<Waymark | null>('copy_settings', { from, to }),
  exportServer: (id: string, folder: string) => call<ServerExport>('export_server', { id, folder }),
  recentLogs: (id: string) => call<{ text: string; error: boolean }[]>('recent_logs', { id }),
  launcherDiagnostics: () => call<LauncherDiagnostics | null>('launcher_diagnostics'),
  diagnosticsReport: () => call<string | null>('diagnostics_report'),
  takePendingCrash: () => call<{ instance: string; report: CrashReport } | null>('take_pending_crash'),
  trail: (id: string) => call<Waymark[]>('trail', { id }),
  pending: (id: string) => call<Pending>('pending_changes', { id }),
  setWaymark: (id: string, label: string) => call<Waymark | null>('set_waymark', { id, label }),
  returnTo: (id: string, waymark: string) => call<Waymark>('return_to_waymark', { id, waymark }),
  /** Goes back to just before one change, while it's still the newest. */
  undoChange: (id: string, waymark: string) => call<Waymark>('undo_change', { id, waymark }),
  search: (source: ContentSource, query: SearchQuery) => call<ContentPage>('search_content', { source, query }),
  searchCategories: (source: ContentSource, kind: ContentKind) => call<SearchCategory[]>('search_categories', { source, kind }),
  curseforgeAvailable: () => call<boolean>('curseforge_available'),
  projectPage: (source: ContentSource, project: string) => call<ProjectPage>('project_page', { source, project }),
  projectVersions: (source: ContentSource, project: string, filter: VersionFilter) =>
    call<VersionList>('project_versions', { source, project, filter }),
  versionChangelog: (source: ContentSource, project: string, version: string) => call<string>('version_changelog', { source, project, version }),
  projectFit: (id: string, source: ContentSource, project: string, kind: ContentKind) => call<Fit | null>('project_fit', { id, source, project, kind }),
  installedModPage: (id: string, hash: string) => call<InstalledPage>('installed_mod_page', { id, hash }),
  installContent: (id: string, source: ContentSource, project: string, kind: ContentKind, version?: string, world?: string) =>
    call<Waymark | null>('install_content', { id, source, project, kind, version, world }),
  installPack: (source: ContentSource, project: string) => call<PackResult>('install_pack', { source, project }),
  inspectPack: (path: string) => call<PackPreview>('inspect_pack', { path }),
  installPackFile: (path: string) => call<PackResult>('install_pack_file', { path }),
  checkUpdates: (id: string) => call<ModUpdate[]>('check_updates', { id }),
  applyUpdates: (id: string, picks: UpdatePick[]) => call<Waymark | null>('apply_updates', { id, picks }),
  accounts: () => call<Account[]>('accounts'),
  beginSignIn: () => call<DeviceLogin>('begin_sign_in'),
  finishSignIn: () => call<Account>('finish_sign_in'),
  setActiveAccount: (uuid: string) => call<Account[]>('set_active_account', { uuid }),
  removeAccount: (uuid: string) => call<Account[]>('remove_account', { uuid }),
  launch: (id: string, join?: Join) => call<void>('launch', { id, join }),
  stopGame: (id: string) => call<void>('stop_game', { id }),
  externalInstances: () => call<ExternalInstance[]>('external_instances'),
  importExternal: (instance: ExternalInstance) => call<LibraryEntry>('import_external', { instance }),
  findCrash: (id: string) => call<CrashSearch>('find_crash', { id }),
  cancelCheck: (id: string) => call<void>('cancel_check', { id }),
  /** Switches off a crashing mod and gives the mods that went off with it for needing it. */
  turnOffCrashing: (id: string, hash: string) => call<CrashMod[]>('turn_off_crashing', { id, hash }),
  goBackAVersion: (id: string, hash: string, needingIt: string[]) => call<Waymark | null>('go_back_a_version', { id, hash, needingIt }),
  settings: () => call<Settings>('settings'),
  saveSettings: (settings: Settings) => call<void>('save_settings', { settings }),
  worlds: (id: string) => call<Worlds>('worlds', { id }),
  recentWorlds: () => call<RecentWorld[]>('recent_worlds'),
  deleteWorld: (id: string, folder: string) => call<Trashed>('delete_world', { id, folder }),
  backUpWorld: (id: string, folder: string) => call<string>('back_up_world', { id, folder }),
  worldBackups: (id: string) => call<WorldBackup[]>('world_backups', { id }),
  restoreBackup: (id: string, file: string) => call<RestoredBackup>('restore_backup', { id, file }),
  deleteBackup: (id: string, file: string) => call<Trashed>('delete_backup', { id, file }),
  dataPacks: (id: string, world: string) => call<LockedMod[]>('data_packs', { id, world }),
  servers: (id: string) => call<SavedServer[]>('servers', { id }),
  addServer: (id: string, name: string, address: string) => call<SavedServer[]>('add_server', { id, name, address }),
  editServer: (id: string, index: number, name: string, address: string) => call<SavedServer[]>('edit_server', { id, index, name, address }),
  removeServer: (id: string, index: number) => call<SavedServer[]>('remove_server', { id, index }),
  serverStatus: (address: string) => call<ServerStatus>('server_status', { address }),
  copyInstance: (id: string, name: string, worlds: boolean) => call<LibraryEntry>('copy_instance', { id, name, worlds }),
  setInstanceGroup: (id: string, group: string | null) => call<LibraryEntry>('set_instance_group', { id, group }),
  setInstanceIcon: (id: string, picture: string | null) => call<LibraryEntry>('set_instance_icon', { id, picture }),
  createShortcut: (id: string) => call<string>('create_shortcut', { id }),
  exportPack: (id: string, target: string, format: 'modrinth' | 'curseforge', name: string, version: string, whole: boolean) =>
    call<PackExport>('export_pack', { id, target, format, name, version, whole }),
  modList: (id: string, format: 'text' | 'markdown' | 'csv') => call<string>('mod_list', { id, format }),
  addLocalFiles: (id: string, kind: ContentKind, paths: string[]) => call<Waymark | null>('add_local_files', { id, kind, paths }),
  logFiles: (id: string) => call<LogFile[]>('log_files', { id }),
  readLog: (id: string, path: string) => call<string>('read_log', { id, path }),
  uploadLog: (text: string) => call<string>('upload_log', { text }),
  manualFiles: (id: string) => call<ManualFile[]>('manual_files', { id }),
  collectManualFiles: (id: string) => call<ManualFile[]>('collect_manual_files', { id }),
  takePendingLaunch: () => call<string | null>('take_pending_launch'),
  shareCode: (id: string) => call<ShareCode>('share_code', { id }),
  installShare: (code: string) => call<{ instance: LibraryEntry; failed: string[] }>('install_share', { code }),
  addStarters: (id: string) => call<StarterResult>('add_starters', { id }),
  sharedSettings: () => call<SharedSettings>('shared_settings'),
  /** Keeps an edited screenshot beside the original and gives back its name. `png` is base64. */
  saveEditedScreenshot: (id: string, file: string, png: string) => call<string>('save_edited_screenshot', { id, file, png }),
  savePicture: (target: string, png: string) => call<void>('save_picture', { target, png }),
  gameOptions: (id: string) => call<GameOptions>('game_options', { id }),
  setGameOptions: (id: string, changes: Record<string, string>) => call<void>('set_game_options', { id, changes }),
  setSharedOptions: (family: SharedSet['family'], changes: Record<string, string>) => call<void>('set_shared_options', { family, changes }),
  /** The game's own words for its settings, in `language` and its mods' too. Give an instance or a family. */
  optionNames: (id: string | null, family: SharedSet['family'] | null, language: string) => call<OptionNames>('option_names', { id, family, language }),
  /** Starts the shared settings over from one instance's. */
  shareSettingsFrom: (id: string) => call<SharedSettings>('share_settings_from', { id }),
  publicServers: (query: ServerQuery) => call<ServerPage>('public_servers', { query }),
  serverCategories: () => call<SearchCategory[]>('server_categories'),
  publicServer: (id: string) => call<ServerDetails>('public_server', { id }),
  serverInstance: (id: string) => call<ServerInstance>('server_instance', { id }),
  keptServers: () => call<KeptServer[]>('kept_servers'),
  keepServer: (server: KeptServer, keep: boolean) => call<KeptServer[]>('keep_server', { server, keep }),
  knownServers: () => call<KnownServer[]>('known_servers'),
  discordAvailable: () => call<boolean>('discord_available'),
  /** Why the sandbox can't be used on this computer, if it can't. */
  sandboxProblem: () => call<string | null>('sandbox_problem'),
  hostStatus: (id: string) => call<HostStatus>('host_status', { id }),
  prepareHost: (id: string) => call<HostStatus>('prepare_host', { id }),
  acceptEula: (id: string) => call<void>('accept_eula', { id }),
  startHost: (id: string) => call<void>('start_host', { id }),
  stopHost: (id: string) => call<void>('stop_host', { id }),
  hostCommand: (id: string, line: string) => call<void>('host_command', { id, line }),
  hostFolder: (id: string) => call<string>('host_folder', { id }),
  screenshots: () => call<Screenshot[]>('screenshots'),
  deleteScreenshot: (id: string, file: string) => call<Trashed>('delete_screenshot', { id, file }),
  skinLibrary: () => call<SkinLibrary>('skin_library'),
  addSkin: (path: string) => call<SavedSkin>('add_skin', { path }),
  updateSkin: (id: string, name: string, variant: SkinVariant) => call<SavedSkin[]>('update_skin', { id, name, variant }),
  removeSkin: (id: string) => call<SavedSkin[]>('remove_skin', { id }),
  skinProfile: () => call<SkinProfile>('skin_profile'),
  wearSkin: (wear: Wear) => call<SkinProfile>('wear_skin', { wear }),
  wearCape: (cape: string | null) => call<SkinProfile>('wear_cape', { cape }),
  madeCapes: () => call<MadeCape[]>('made_capes'),
  /** Keeps a cape drawn in the window, given as base64 PNG, so it can be worn. */
  makeCape: (name: string, png: string) => call<MadeCape>('make_cape', { name, png }),
  removeMadeCape: (id: string) => call<MadeCape[]>('remove_made_cape', { id }),
  /** Shows a made cape in game in place of the player's real one, on this computer only. */
  wearMadeCape: (id: string) => call<SkinProfile>('wear_made_cape', { id }),
  /** Writes a cape drawn in the window, given as base64 PNG, to a path the player picked. */
  saveCape: (target: string, png: string) => call<void>('save_cape', { target, png }),
  /** Downloads a picture from a link, or the preview picture of a page like a GIF's on Tenor. */
  pictureFromLink: (link: string) => call<ArrayBuffer>('picture_from_link', { link }),
  trashed: () => call<Trashed[]>('trashed'),
  restoreTrashed: (id: string) => call<Trashed>('restore_trashed', { id }),
  eraseTrashed: (id: string) => call<void>('erase_trashed', { id }),
  reclaimSpace: () => call<number>('reclaim_space'),
  tasks: () => call<TaskView[]>('tasks'),
  pauseTask: (id: string, paused: boolean) => call<boolean>('pause_task', { id, paused }),
  cancelTask: (id: string) => call<boolean>('cancel_task', { id }),
  repair: (id: string) => call<RepairReport>('repair', { id }),
  friendsOpen: () => call<boolean>('friends_open'),
  friendAccount: () => call<string | null>('friend_account'),
  friendSignIn: (username: string, password: string) => call<string>('friend_sign_in', { username, password }),
  friendSignUp: (username: string, password: string) => call<string>('friend_sign_up', { username, password }),
  friendSignOut: () => call<void>('friend_sign_out'),
  friendDeleteAccount: () => call<void>('friend_delete_account'),
  friendOverview: () => call<FriendOverview>('friend_overview'),
  friendRequest: (username: string) => call<void>('friend_request', { username }),
  friendRespond: (request: string, accept: boolean) => call<void>('friend_respond', { request, accept }),
  friendRemove: (other: string) => call<void>('friend_remove', { other }),
  friendBlock: (other: string) => call<void>('friend_block', { other }),
  friendUnblock: (other: string) => call<void>('friend_unblock', { other }),
  friendShowStatus: (shown: boolean) => call<void>('friend_show_status', { shown }),
  friendSendInstance: (friend: string, instance: string) => call<string[]>('friend_send_instance', { friend, instance }),
  friendJoin: (friend: string) => call<{ instance: LibraryEntry; failed: string[] }>('friend_join', { friend }),
  openHostToFriends: (id: string, open: boolean) => call<HostStatus>('open_host_to_friends', { id, open }),
  friendInstallShare: (share: string) => call<{ instance: LibraryEntry; failed: string[] }>('friend_install_share', { share }),
  friendDropShare: (share: string) => call<void>('friend_drop_share', { share }),
  sharedOverview: () => call<SharedOverview>('shared_overview'),
  sendPreview: (id: string) => call<SendPreview>('send_preview', { id }),
  sendShared: (id: string, leftOut: string[]) => call<number>('send_shared', { id, leftOut }),
  stopSharing: (shared: string) => call<void>('stop_sharing', { shared }),
  shareInvite: (shared: string, friend: string) => call<void>('share_invite', { shared, friend }),
  shareRemove: (shared: string, member: string) => call<void>('share_remove', { shared, member }),
  shareMakeCode: (shared: string, days: number, uses: number) => call<InviteCode>('share_make_code', { shared, days, uses }),
  shareUseCode: (code: string) => call<string>('share_use_code', { code }),
  shareReport: (shared: string, why: string) => call<void>('share_report', { shared, why }),
  sharedPreview: (shared: string, instance?: string) => call<SharedPreview>('shared_preview', { shared, instance }),
  installShared: (shared: string) => call<PackResult>('install_shared', { shared }),
  leaveShared: (shared: string) => call<void>('leave_shared', { shared }),
  updateStatus: () => call<UpdateStatus>('update_status'),
  checkForUpdate: () => call<string | null>('check_for_update'),
  installUpdate: () => call<void>('install_update'),
};

export function onCoreEvent(handler: (event: CoreEvent) => void) {
  if (inTauri) listen<CoreEvent>('waymark://event', (e) => handler(e.payload));
}

export function onGameLog(handler: (batch: LogBatch) => void) {
  if (inTauri) listen<LogBatch>('waymark://log', (e) => handler(e.payload));
}

/** A new version finished downloading. */
export function onUpdateReady(handler: (version: string) => void) {
  if (inTauri) listen<string>('waymark://update', (e) => handler(e.payload));
}

/** A desktop shortcut was used while the launcher was already open. */
export function onLaunchRequest(handler: () => void) {
  if (inTauri) listen('waymark://launch', handler);
}

export type DropEvent = { kind: 'over' } | { kind: 'leave' } | { kind: 'drop'; paths: string[] };

export async function onFileDrop(handler: (event: DropEvent) => void) {
  if (!inTauri) return;
  const { getCurrentWebview } = await import('@tauri-apps/api/webview');
  await getCurrentWebview().onDragDropEvent(({ payload }) => {
    if (payload.type === 'drop') handler({ kind: 'drop', paths: payload.paths });
    else if (payload.type === 'leave') handler({ kind: 'leave' });
    else handler({ kind: 'over' });
  });
}

export async function openExternal(url: string) {
  if (inTauri) {
    const { openUrl } = await import('@tauri-apps/plugin-opener');
    await openUrl(url);
  } else {
    window.open(url, '_blank');
  }
}

export async function openFolder(path: string) {
  if (inTauri) await invoke('open_folder', { path });
}

/** Opens the folder a file is in, with the file selected. */
export async function showFile(path: string) {
  if (!inTauri) return;
  const { revealItemInDir } = await import('@tauri-apps/plugin-opener');
  // Windows only finds a file written its own way.
  await revealItemInDir(path.includes('\\') ? path.replaceAll('/', '\\') : path);
}

/** Icons from inside jars are served by the app, and the rest are ordinary URLs. */
export function iconUrl(icon: string | undefined | null): string | null {
  if (!icon) return null;
  if (!icon.startsWith('local:')) return icon;
  return inTauri ? convertFileSrc(icon.slice('local:'.length), 'waymark-icon') : null;
}

/** A picture from the data folder, like `world/<instance>/<folder>`. */
export function localImage(path: string): string | undefined {
  return inTauri ? convertFileSrc(path, 'waymark-icon') : undefined;
}

/** An instance's picture, or undefined to use its generated art. */
export function instanceIcon(entry: LibraryEntry, tick = 0): string | undefined {
  if (entry.icon !== 'custom') return entry.icon;
  const url = localImage(`instance/${entry.id}`);
  return url && `${url}?v=${tick}`;
}

export async function pickSavePath(defaultPath: string, name: string, extension: string): Promise<string | null> {
  if (!inTauri) return null;
  const { save } = await import('@tauri-apps/plugin-dialog');
  return save({ defaultPath, filters: [{ name, extensions: [extension] }] });
}

export async function pickImage(): Promise<string | null> {
  if (!inTauri) return null;
  const { open } = await import('@tauri-apps/plugin-dialog');
  const picked = await open({ filters: [{ name: 'Image', extensions: ['png', 'jpg', 'jpeg'] }] });
  return typeof picked === 'string' ? picked : null;
}

export async function pickFolder(): Promise<string | null> {
  if (!inTauri) return null;
  const { open } = await import('@tauri-apps/plugin-dialog');
  const picked = await open({ directory: true });
  return typeof picked === 'string' ? picked : null;
}

export async function pickSkinFile(): Promise<string | null> {
  if (!inTauri) return null;
  const { open } = await import('@tauri-apps/plugin-dialog');
  const picked = await open({ filters: [{ name: 'Skin', extensions: ['png'] }] });
  return typeof picked === 'string' ? picked : null;
}

export async function pickPackFile(): Promise<string | null> {
  if (!inTauri) return null;
  const { open } = await import('@tauri-apps/plugin-dialog');
  const picked = await open({ filters: [{ name: 'Modpack', extensions: ['mrpack', 'zip'] }] });
  return typeof picked === 'string' ? picked : null;
}

import { api, iconUrl, inTauri, onCoreEvent, onFileDrop, onGameLog, onLaunchRequest, onUpdateReady, openFolder } from './api';
import type { Account, ApiError, ContentKind, ContentSource, CoreEvent, CrashReport, CrashSearch, FriendOverview, GameVersion, Join, LibraryEntry, LoaderKind, LockedMod, PackResult, PackUpdateReport, ProjectTarget, SharedOverview, Starter, TaskView, Trying, Waymark } from './api';
import { asSentence, explain, report } from './errors';
import type { Explained } from './errors';
import { FIRST_YEAR, versionName } from './time-machine';

const FRIENDS_EVERY = 60000;
/** How long Play waits to hear about an update to a shared instance. */
const SHARED_WAIT = 2500;

/** The list kept for every version, next to each version's own. */
export const EVERY_VERSION = '*';

/** Vanilla has no mods and nothing to run shaders with. Matches `fits` in the core. */
export function starterFits(kind: ContentKind, loader: LoaderKind): boolean {
  if (kind === 'resourcepack') return true;
  return (kind === 'mod' || kind === 'shader') && loader !== 'vanilla';
}

/** What a new instance on `minecraft` gets: its own list, then the shared one, each project once. */
export function startersFor(lists: Record<string, Starter[]> | undefined, minecraft: string): Starter[] {
  const chosen: Starter[] = [];
  for (const starter of [...(lists?.[minecraft] ?? []), ...(lists?.[EVERY_VERSION] ?? [])]) {
    if (!chosen.some((other) => other.source === starter.source && other.project === starter.project)) chosen.push(starter);
  }
  return chosen;
}

export type View = 'library' | 'discover' | 'servers' | 'skins' | 'screenshots' | 'friends' | 'settings' | 'timemachine';
export type InstanceTab = 'mods' | 'resourcepacks' | 'shaders' | 'worlds' | 'trail' | 'logs' | 'share' | 'server' | 'settings';

/** A new version of a shared instance. `play` means the player pressed Play to get here. */
export interface SharedUpdate { instance: string; play: boolean; join?: Join }

export interface TaskState extends TaskView {
  /** Bytes a second, once there's enough to tell. */
  rate: number | null;
  /** When and where the rate was last worked out. */
  sample: { at: number; done: number; total: number } | null;
}

export interface FinishedTask {
  id: string;
  title: string;
  result: 'done' | 'failed' | 'cancelled';
  at: string;
  message?: string;
}

const FINISHED_KEPT = 20;
const starting = (task: Partial<TaskView> & { id: string; title: string }): TaskState => ({ done: 0, total: 0, detail: 'Starting', downloading: false, paused: false, rate: null, sample: null, ...task });

/** Averages the speed over about a second, so it can be read. */
function measure(task: TaskState, now: number) {
  const last = task.sample;
  if (!task.downloading || !last || last.total !== task.total || task.done < last.done) {
    task.rate = null;
    task.sample = task.downloading ? { at: now, done: task.done, total: task.total } : null;
    return;
  }
  const elapsed = now - last.at;
  if (elapsed < 500) return;
  const rate = ((task.done - last.done) * 1000) / elapsed;
  task.rate = task.rate === null || elapsed > 5000 ? rate : task.rate * 0.6 + rate * 0.4;
  task.sample = { at: now, done: task.done, total: task.total };
}

export interface Toast {
  id: number;
  tone: 'info' | 'good' | 'bad';
  title: string;
  detail?: string;
  action?: ToastAction;
  /** The original error message, shown small for the ones a sentence can't fully explain. */
  technical?: string;
  /** Everything about a failure, for the Copy details button. */
  details?: string;
}

export interface ToastExtra {
  /** Doesn't go by itself, for news that can arrive long after it was asked for. */
  stays?: boolean;
  technical?: string;
  details?: string;
}

export interface ToastAction {
  label: string;
  run: () => void;
}

export interface MenuItem {
  label: string;
  run: () => void;
  danger?: boolean;
}

export interface InstanceDialog {
  kind: 'copy' | 'group' | 'export' | 'share' | 'landscape';
  id: string;
}

export interface UnverifiedPack {
  /** Missing for a pack file that hasn't been installed yet. */
  instance?: string;
  name: string;
  files: string[];
  /** They came with an update, so the way out is undoing it rather than deleting the instance. */
  updated?: boolean;
  /** What was waiting on the answer. It opens the game, so it only runs once the player keeps the pack. */
  then?: () => void;
  /** Whether `then` starts the game for the player to play. */
  plays?: boolean;
  /** Set while nothing is installed yet, and told whether to go ahead. */
  answer?: (install: boolean) => void;
}

export interface LogLine {
  text: string;
  error: boolean;
}

const MAX_LOG_LINES = 8000;
/** Old lines are dropped in batches like this, so most new lines are a plain append. */
const LOG_TRIM = 1000;
const TOAST_MS = 6000;
/** Long enough to read the message and change your mind. */
const UNDO_TOAST_MS = 12000;
/** Errors stay until they're dismissed, so a long run of them is cut to the newest. */
const MAX_TOASTS = 5;

/** Something on another screen to land on, set just before going there. */
export type Prefill = { where: 'discover' | 'mods'; text: string };

class AppState {
  view = $state<View>('library');
  selected = $state<string | null>(null);
  tab = $state<InstanceTab>('mods');
  discoverTarget = $state<string | undefined>(undefined);
  discoverKind = $state<ContentKind | undefined>(undefined);
  /** Counts requests for a certain part of Discover, which may already be open. */
  discoverTick = $state(0);

  /** Open project pages, newest last, so Back retraces links between projects. */
  pages = $state<ProjectTarget[]>([]);
  /** What each instance has, because pages and search share the answer. */
  installed = $state(new Map<string, Set<string>>());

  library = $state<LibraryEntry[]>([]);
  /** The year the time machine is at, kept while the player looks elsewhere. */
  timeYear = $state(FIRST_YEAR);
  /** The version the time machine is getting ready. */
  travelling = $state<string | null>(null);
  /** The instance a mod is being tried in, which stays out of the library. */
  trying = $state<LibraryEntry | undefined>(undefined);
  /** What's being got ready to try. */
  gettingTry = $state<Trying | null>(null);
  /** The game for a try is on its way. */
  startingTry = $state(false);
  accounts = $state<Account[]>([]);
  tasks = $state<TaskState[]>([]);
  /** What ended since the window opened, newest first. */
  finishedTasks = $state<FinishedTask[]>([]);
  toasts = $state<Toast[]>([]);
  crash = $state<{ instance: string; report: CrashReport } | null>(null);
  /** Searches for a crashing mod by instance: still going, or what came of it until it's dismissed. */
  crashSearches = $state<Record<string, CrashSearch | 'running'>>({});
  /** Program files a pack carried itself, waiting for the player to look. */
  unverified = $state<UnverifiedPack | null>(null);
  /** `import` opens the New instance dialog on its Import tab. */
  /** The part of Settings on show, kept while the player looks elsewhere. */
  settingsSection = $state('appearance');
  /** `import-all` opens the import list and starts importing everything in it. */
  dialog = $state<'none' | 'new' | 'presets' | 'import' | 'import-all' | 'signin'>('none');
  /** Why the sign-in dialog opened, when something asked for it. */
  signInReason = $state<string | null>(null);
  /** Why the library couldn't be read, so the page can say so instead of looking empty. */
  libraryError = $state<Explained | null>(null);
  /** The computer says it has a connection. */
  online = $state(typeof navigator === 'undefined' ? true : navigator.onLine);
  /** A request failed for want of a connection, and nothing has got through since. */
  unreachable = $state(false);
  /** A search to start with, for Discover or an instance's Mods tab. */
  prefill = $state<Prefill | null>(null);
  /** A field in instance settings to put the cursor in when it opens. */
  focusField = $state<string | null>(null);
  /** A log to show when the Logs tab opens, and whether to offer sharing it. */
  logPick = $state<{ instance: string; path: string; share?: boolean } | null>(null);
  /** The waymark a change was saved as, so the Waymarks tab can select the one before it. */
  trailPick = $state<{ instance: string; after: string } | null>(null);
  instanceDialog = $state<InstanceDialog | null>(null);
  menu = $state<{ x: number; y: number; up?: boolean; items: MenuItem[] } | null>(null);
  dragging = $state(false);
  /** Bumped when an instance's picture changes, so the old one isn't kept. */
  iconTick = $state(0);
  /** Skins dropped on the window, for the Skins page to pick up. */
  droppedSkins = $state<string[]>([]);
  loaded = $state(false);
  /** A new version that has downloaded and is waiting to install. */
  update = $state<string | null>(null);
  version = $state('');
  friendsAvailable = $state(false);
  friendAccount = $state<string | null>(null);
  friends = $state<FriendOverview | null>(null);
  /** Missing while signed out, or while the server can't say. */
  shared = $state<SharedOverview | null>(null);
  /** A shared instance the player is looking at before installing it. */
  sharedOffer = $state<string | null>(null);
  sharedUpdate = $state<SharedUpdate | null>(null);

  /** Log text stays out of reactive state; the tick says when it changed. */
  logs = new Map<string, LogLine[]>();
  logTick = $state(0);

  /** Bumped whenever an instance's contents change, so open tabs reload. */
  contentTick = $state(0);

  private toastId = 0;

  get activeAccount(): Account | undefined {
    return this.accounts.find((a) => a.active);
  }

  /** No connection, as far as Waymark Launcher can tell. */
  get offline(): boolean {
    return !this.online || this.unreachable;
  }

  /** Something reached the internet, so the offline line can go. */
  reached() {
    this.unreachable = false;
  }

  /** Opens the sign-in dialog, saying what it's for. */
  askToSignIn(reason?: string) {
    this.signInReason = reason ?? null;
    this.dialog = 'signin';
  }

  /** The instance on screen, if there is one. */
  get current(): LibraryEntry | undefined {
    return this.selected ? this.entry(this.selected) : undefined;
  }

  /** What the Play bar speaks for: the instance on screen, or else the last one played. */
  get focused(): LibraryEntry | undefined {
    if (this.current) return this.current;
    const newest = (entry: LibraryEntry) => entry.lastPlayed ?? '';
    return [...this.library].sort((a, b) => Number(b.running) - Number(a.running) || newest(b).localeCompare(newest(a)))[0];
  }

  /** Where an install goes when nothing has said otherwise. */
  get target(): LibraryEntry | undefined {
    return this.current ?? this.library[0];
  }

  /** Mods and shaders need a loader. Resource packs, data packs and modpacks don't. */
  canTake(entry: LibraryEntry, kind: ContentKind): boolean {
    return entry.loader.kind !== 'vanilla' || (kind !== 'mod' && kind !== 'shader');
  }

  /** The instances this kind of content can be installed into. */
  targets(kind: ContentKind): LibraryEntry[] {
    return this.library.filter((entry) => this.canTake(entry, kind));
  }

  get canGoBack(): boolean {
    return this.pages.length > 0 || this.view === 'timemachine' || (this.view === 'library' && !!this.current) || (this.view === 'discover' && !!this.discoverTarget);
  }

  back() {
    if (this.pages.length) this.closeProject();
    else if (this.view === 'timemachine') this.go('library');
    else if (this.view === 'discover' && this.discoverTarget) this.open(this.discoverTarget, this.tab);
    else this.selected = null;
  }

  entry(id: string): LibraryEntry | undefined {
    return this.library.find((e) => e.id === id) ?? (this.trying?.id === id ? this.trying : undefined);
  }

  get project(): ProjectTarget | undefined {
    return this.pages.at(-1);
  }

  go(view: View, discoverTarget?: string, discoverKind?: ContentKind) {
    this.view = view;
    this.discoverTarget = discoverTarget;
    this.discoverKind = discoverKind;
    if (discoverTarget || discoverKind) this.discoverTick++;
    this.pages = [];
    if (view === 'library') this.selected = null;
  }

  open(id: string, tab: InstanceTab = 'mods') {
    this.selected = id;
    this.tab = tab === 'mods' && this.entry(id)?.loader.kind === 'vanilla' ? 'worlds' : tab;
    this.view = 'library';
    this.pages = [];
  }

  openProject(target: ProjectTarget) {
    this.pages.push(target);
  }

  closeProject() {
    this.pages.pop();
  }

  /** Opens a mod from an instance, wherever its page turns out to live. */
  openMod(instance: string, mod: LockedMod) {
    const preview = { title: mod.name, icon: iconUrl(mod.icon) };
    if (mod.source.kind === 'manual') this.openProject({ hash: mod.hash, instance, preview });
    else this.openProject({ source: mod.source.kind, id: String(mod.source.project), instance, preview });
  }

  async loadInstalled(instance: string) {
    const found = await api.installedProjects(instance).catch(() => []);
    this.installed = new Map(this.installed).set(instance, new Set(found));
  }

  /** Whether an instance has a project, or for a modpack, whether any instance came from it. */
  isInstalled(item: { source: ContentSource; id: string; kind: ContentKind; title?: string }, instance: string): boolean {
    const key = `${item.source}:${item.id}`;
    if (item.kind === 'modpack') return this.library.some((entry) => entry.packProject === key);
    const have = this.installed.get(instance);
    return !!have && (have.has(key) || have.has(`${item.kind}:${item.title}`.toLowerCase()));
  }

  /** Installs to an instance, or for a modpack creates one, and says if it worked. */
  async install(item: { source: ContentSource; id: string; kind: ContentKind; title: string }, instance: string, version?: string, world?: string) {
    try {
      if (item.kind === 'modpack') {
        await this.packInstalled(await api.installPack(item.source, item.id));
      } else {
        await api.installContent(instance, item.source, item.id, item.kind, version, world);
        await Promise.all([this.refresh(), this.loadInstalled(instance)]);
        this.contentTick++;
      }
    } catch (error) {
      this.fail(error, `Could not install ${item.title}`);
    }
  }

  /** Opens a pack's new instance, and asks the player to look at anything it carried itself. */
  async packInstalled(result: PackResult, seen: string[] = []) {
    await this.refresh();
    this.open(result.instance.id);
    const files = (result.unverified ?? []).filter((file) => !seen.includes(file));
    if (files.length) this.unverified = { instance: result.instance.id, name: result.instance.name, files };
  }

  /** Installs a pack from this computer, asking first if it carries programs no store knows. */
  async installPackFile(path: string) {
    try {
      const { name, unverified } = await api.inspectPack(path);
      if (unverified.length) {
        const go = await new Promise<boolean>((answer) => (this.unverified = { name, files: unverified, answer }));
        if (!go) return;
      }
      await this.packInstalled(await api.installPackFile(path), unverified);
    } catch (error) {
      this.fail(error, 'Could not install that pack');
    }
  }

  /** Tests an instance out of sight until the mod that crashes it is found. */
  async findCrash(id: string) {
    this.open(id);
    if (this.crashSearches[id] === 'running') return;
    this.crashSearches[id] = 'running';
    try {
      const found = await api.findCrash(id);
      if (found.result === 'cancelled') delete this.crashSearches[id];
      else this.crashSearches[id] = found;
      this.contentTick++;
      await this.refresh();
      if (found.result !== 'cancelled' && (this.view !== 'library' || this.selected !== id)) {
        this.toast('info', `Finished testing ${this.entry(id)?.name ?? 'that instance'}`, undefined, { label: 'See what it found', run: () => this.open(id) }, { stays: true });
      }
    } catch (error) {
      delete this.crashSearches[id];
      this.fail(error, 'Could not look for the cause');
    }
  }

  /** Puts one crashing mod back to the version it had before. Says whether it worked. */
  async goBackAVersion(id: string, hash: string, needingIt: string[] = []): Promise<boolean> {
    try {
      const mark = await api.goBackAVersion(id, hash, needingIt);
      if (mark) this.changed(id, mark);
      this.contentTick++;
      await this.refresh();
      return true;
    } catch (error) {
      this.fail(error, 'Could not go back to that version');
      return false;
    }
  }

  async start() {
    onCoreEvent((event) => this.handle(event));
    // The window closes during play, and a download can go on or wait without it.
    api.tasks().then((running) => {
      for (const task of running) if (!this.tasks.some((other) => other.id === task.id)) this.tasks.push(starting(task));
    }, () => {});
    // Instances can change while Waymark is in the background, for example when
    // a tool's installer adds a pre-launch command, so coming back rereads them.
    window.addEventListener('focus', () => this.refresh().catch(() => {}));
    window.addEventListener('online', () => {
      this.online = true;
      this.unreachable = false;
    });
    window.addEventListener('offline', () => (this.online = false));
    onGameLog((batch) => {
      const lines = this.logs.get(batch.instance) ?? [];
      for (const line of batch.lines) lines.push(line);
      if (lines.length > MAX_LOG_LINES + LOG_TRIM) lines.splice(0, lines.length - MAX_LOG_LINES);
      this.logs.set(batch.instance, lines);
      this.logTick++;
    });
    const [library] = await Promise.allSettled([this.refresh(), this.refreshAccounts()]);
    if (library.status === 'rejected') this.libraryError = explain(library.reason);
    this.loaded = true;
    await this.recover();
    await this.noticeLauncherCrash();
    onLaunchRequest(() => this.launchRequested());
    onFileDrop((event) => {
      this.dragging = event.kind === 'over';
      if (event.kind === 'drop') this.dropFiles(event.paths);
    });
    await this.launchRequested();
    this.watchUpdates();
    this.watchFriends();
    if (!inTauri) {
      const { applyPreview } = await import('./mock');
      applyPreview(this);
    }
  }

  private async launchRequested() {
    const id = await api.takePendingLaunch().catch(() => null);
    if (id) await this.play(id);
  }

  /** Files dropped on the window go wherever makes sense for what's on screen. */
  async dropFiles(paths: string[]) {
    const ending = (...names: string[]) => paths.filter((path) => names.some((name) => path.toLowerCase().endsWith(name)));
    const [images, jars, packs, zips] = [ending('.png'), ending('.jar'), ending('.mrpack'), ending('.zip')];
    if (images.length && this.view === 'skins') this.droppedSkins = images;
    const instance = this.current?.id;
    const vanilla = this.current?.loader.kind === 'vanilla';
    if (jars.length && !instance) this.toast('bad', 'Open an instance first', 'Mods go into the instance on screen.');
    if (jars.length && vanilla) this.toast('bad', "Vanilla instances don't use mods", 'Make an instance with a mod loader for these.');
    const zipKind = this.tab === 'shaders' ? 'shader' : this.tab === 'resourcepacks' ? 'resourcepack' : null;
    try {
      if (instance && jars.length && !vanilla) await this.addFiles(instance, 'mod', jars);
      if (instance && zipKind && zips.length && this.view === 'library' && (!vanilla || zipKind === 'resourcepack')) await this.addFiles(instance, zipKind, zips);
      for (const pack of [...packs, ...(zipKind ? [] : zips)]) {
        await this.installPackFile(pack);
      }
    } catch (error) {
      this.fail(error, 'Could not install that file');
    }
  }

  private async addFiles(instance: string, kind: ContentKind, paths: string[]) {
    const mark = await api.addLocalFiles(instance, kind, paths);
    if (mark) this.changed(instance, mark);
    await this.refresh();
    this.contentTick++;
  }

  /**
   * Says a change was saved as a waymark, with a button to the Waymarks tab, where
   * the one before it is already selected so going back is one more press.
   */
  /**
   * Says a change was made. When the change has its own waymark, Undo puts the
   * instance straight back; otherwise the way back is through Waymarks.
   */
  changed(instance: string, mark: Waymark | string, detail?: string, title?: string) {
    const label = title ?? (typeof mark === 'string' ? mark : mark.label);
    if (typeof mark === 'string') {
      this.toast('good', label, detail ?? 'You can undo this from Waymarks.', { label: 'Open Waymarks', run: () => this.showWaymarks(instance) });
      return;
    }
    this.toast('good', label, detail, { label: 'Undo', run: () => this.undo(instance, mark) });
  }

  /** Puts an instance back the way it was just before one change. */
  async undo(instance: string, mark: Waymark) {
    try {
      await api.undoChange(instance, mark.id);
      await Promise.all([this.refresh(), this.loadInstalled(instance)]);
      this.contentTick++;
      this.toast('good', `Undid ${mark.label}`, undefined, { label: 'Open Waymarks', run: () => this.showWaymarks(instance) });
    } catch (error) {
      this.fail(error, "Couldn't undo that");
    }
  }

  showWaymarks(instance: string, after?: string) {
    this.trailPick = after ? { instance, after } : null;
    this.open(instance, 'trail');
  }

  /** Says once if Waymark Launcher itself stopped unexpectedly last time. */
  private async noticeLauncherCrash() {
    if (!inTauri) return;
    const diagnostics = await api.launcherDiagnostics().catch(() => null);
    if (!diagnostics?.lastCrash) return;
    this.toast(
      'bad',
      'Waymark Launcher closed unexpectedly last time',
      'What happened is in its log folder. Copy diagnostics in Settings gathers it for a support email.',
      { label: 'Open log folder', run: () => openFolder(diagnostics.folder) },
    );
  }

  /** The window closes during play, so a new one picks up what it missed. */
  private async recover() {
    if (!inTauri) return;
    for (const entry of [...this.library, ...(this.trying ? [this.trying] : [])].filter((e) => e.running)) {
      this.logs.set(entry.id, await api.recentLogs(entry.id));
      this.logTick++;
    }
    const crash = await api.takePendingCrash();
    if (crash) this.crash = crash;
  }

  /** What's waiting for the player, for the number beside Friends. */
  get friendAlerts(): number {
    const offers = this.shared?.joined.filter((one) => !one.accepted).length ?? 0;
    return (this.friends?.incoming.length ?? 0) + (this.friends?.shares.length ?? 0) + offers;
  }

  private async watchFriends() {
    if (!inTauri) return;
    this.friendsAvailable = await api.friendsOpen();
    if (!this.friendsAvailable) return;
    this.friendAccount = await api.friendAccount().catch(() => null);
    await this.loadFriends();
    setInterval(() => this.loadFriends(), FRIENDS_EVERY);
  }

  /** A failed refresh keeps what's on screen, because the server may just be away. */
  async loadFriends() {
    if (!this.friendAccount) return;
    void this.loadShared();
    try {
      this.friends = await api.friendOverview();
      this.reached();
    } catch {
      // The friends server can be away on its own, so this alone doesn't count as offline.
    }
  }

  async loadShared() {
    if (!this.friendAccount) return;
    try {
      this.shared = await api.sharedOverview();
    } catch {
      // The same goes here.
    }
  }

  signedOutOfFriends() {
    this.friendAccount = null;
    this.friends = null;
    this.shared = null;
  }

  /** Whether the owner of a shared instance sent something new. Play doesn't wait long for the answer. */
  private async hasSharedUpdate(id: string): Promise<boolean> {
    const entry = this.entry(id);
    if (entry?.sharing?.role !== 'member' || entry.running || !this.friendAccount || this.offline) return false;
    const waited = new Promise<null>((done) => setTimeout(() => done(null), SHARED_WAIT));
    return !!(await Promise.race([api.checkPackUpdate(id).catch(() => null), waited]));
  }

  /** Says what an update to a pack did, and has it checked unless the game is about to start anyway. */
  async packUpdated(id: string, report: PackUpdateReport, checked = true) {
    const notes = [
      report.kept.length ? `Kept ${report.kept.length} of your changes.` : '',
      report.stayedRemoved.length ? `${report.stayedRemoved.length} files you removed stayed out.` : '',
      report.minecraftChanged ? 'Minecraft changed version, so check that your own mods still fit.' : '',
      'You can undo this from Waymarks.',
    ];
    // One sentence a line, so each is translated on its own.
    this.changed(id, `Updated to ${report.version}`, notes.filter(Boolean).join('\n'));
    this.contentTick++;
    // Files still to be fetched by hand would stop the game, and the check would undo the update.
    const check = report.manual.length || !checked ? undefined : () => void this.checkUpdate(id);
    if (report.unverified.length) this.unverified = { instance: id, name: this.entry(id)?.name ?? '', files: report.unverified, updated: true, then: check };
    else check?.();
    await this.refresh();
  }

  /** Rust does the checking, so this only hears about it. */
  private watchUpdates() {
    if (!inTauri) return;
    onUpdateReady((version) => (this.update = version));
    api.updateStatus().then((status) => {
      this.version = status.current;
      this.update = status.ready;
    });
  }

  async installUpdate() {
    try {
      await api.installUpdate();
    } catch (error) {
      this.fail(error, 'Could not install the update');
    }
  }

  async refresh() {
    const all = await api.library();
    this.library = all.filter((entry) => !entry.trying);
    this.trying = all.find((entry) => entry.trying);
    this.libraryError = null;
  }

  /** Tries reading the library again after it failed at startup. */
  async retryLibrary() {
    try {
      await this.refresh();
    } catch (error) {
      this.libraryError = explain(error);
    }
  }

  async refreshAccounts() {
    this.accounts = await api.accounts();
  }

  private endTask(id: string, result: FinishedTask['result'], message?: string) {
    const task = this.tasks.find((t) => t.id === id);
    if (!task) return;
    this.tasks = this.tasks.filter((t) => t.id !== id);
    this.finishedTasks = [{ id, title: task.title, result, at: new Date().toISOString(), message }, ...this.finishedTasks].slice(0, FINISHED_KEPT);
  }

  taskPaused(id: string, paused: boolean) {
    const task = this.tasks.find((t) => t.id === id);
    if (task) Object.assign(task, { paused, rate: null, sample: null });
  }

  /** Checks every file of an instance and fetches the damaged ones again. */
  async repair(id: string) {
    const name = this.entry(id)?.name ?? 'That instance';
    try {
      const report = await api.repair(id);
      this.contentTick++;
      const lines = [
        report.game === 1 ? '1 game file was damaged or missing.' : report.game ? `${report.game} game files were damaged or missing.` : '',
        report.content.length ? `Replaced damaged files: ${report.content.join(', ')}.` : '',
        report.lost.length ? `These are damaged too, but no store has the exact file, so install them again: ${report.lost.join(', ')}.` : '',
      ].filter(Boolean);
      if (!lines.length) this.toast('good', `Nothing is wrong with ${name}`, `Checked ${report.checked} files.`);
      else this.toast(report.lost.length ? 'bad' : 'good', `Repaired ${name}`, lines.join('\n'), undefined, { stays: true });
    } catch (error) {
      this.fail(error, `Could not repair ${name}`);
    }
  }

  private handle(event: CoreEvent) {
    switch (event.type) {
      case 'taskStarted':
        if (!this.tasks.some((task) => task.id === event.id)) this.tasks.push(starting({ id: event.id, title: event.title }));
        break;
      case 'taskProgress': {
        const task = this.tasks.find((t) => t.id === event.id);
        if (!task) break;
        Object.assign(task, { done: event.done, total: event.total, detail: event.detail, downloading: event.downloading });
        measure(task, performance.now());
        break;
      }
      case 'taskFinished':
        this.endTask(event.id, 'done');
        break;
      case 'taskCancelled':
        this.endTask(event.id, 'cancelled');
        break;
      case 'taskFailed':
        this.endTask(event.id, 'failed', asSentence(event.message));
        break;
      case 'gameStarted':
        this.logs.set(event.instance, []);
        this.logTick++;
        this.refresh();
        break;
      case 'serverStopped':
        this.contentTick++;
        break;
      case 'backupFailed':
        this.toast('bad', `Could not back up ${event.world}`, ['The game started without a new backup.', asSentence(event.message)].join('\n'));
        break;
      case 'gameExited':
        this.refresh();
        this.contentTick++;
        if (event.crash) this.crash = { instance: event.instance, report: event.crash };
        break;
    }
  }

  /** Quietly starts the game after an update, and says what had to go back, if anything. */
  async checkUpdate(id: string) {
    const name = this.entry(id)?.name ?? 'That instance';
    try {
      const check = await api.checkStart(id);
      if (check.result === 'passed') this.toast('good', `${name} still starts`, 'Waymark Launcher tried the update and it loads.');
      else if (check.result === 'unclear') this.toast('info', `${name} took too long to check`, 'The update stayed. You can undo it from Waymarks.', { label: 'Open Waymarks', run: () => this.showWaymarks(id) });
      else if (check.result === 'failed') {
        this.toast('bad', `That update stopped ${name} from starting`, `You changed ${name} while it was being checked, so nothing was undone. ${check.reason}`, { label: 'Open Waymarks', run: () => this.showWaymarks(id) });
      } else if (check.result === 'undone') {
        this.toast('bad', `That update stopped ${name} from starting`, `Waymark Launcher put it back the way it was. ${check.reason}`);
        this.contentTick++;
        await this.refresh();
      } else if (check.result === 'kept') {
        const [first] = check.undone;
        const one = check.undone.length === 1;
        const title = !one ? `Put ${check.undone.length} updates back` : first.back ? `Put ${first.name} back to ${first.back}` : `Left out ${first.name}`;
        const lines = [
          one ? `The new version stopped ${name} from starting.` : `These stopped ${name} from starting: ${check.undone.map((mod) => mod.name).join(', ')}.`,
          check.kept ? 'Your other updates stayed.' : '',
          asSentence(check.reason),
        ];
        this.toast('info', title, lines.filter(Boolean).join('\n'), { label: 'Open Waymarks', run: () => this.showWaymarks(id) }, { stays: true });
        this.contentTick++;
        await this.refresh();
      } else if (check.result === 'alreadyBroken') {
        const lines = ["It doesn't start without the update either, so the update stayed.", asSentence(check.reason)];
        this.toast('bad', `${name} doesn't start`, lines.join('\n'), { label: 'Find the cause', run: () => void this.findCrash(id) });
      }
    } catch (error) {
      this.fail(error, 'Could not check the update');
    }
  }

  /** Errors stay until dismissed, so they can be read and copied. Most of the rest go by themselves. */
  toast(tone: Toast['tone'], title: string, detail?: string, action?: ToastAction, extra: ToastExtra = {}) {
    if (tone === 'bad' && this.toasts.some((t) => t.tone === 'bad' && t.title === title && t.detail === detail)) return;
    const id = ++this.toastId;
    this.toasts = [...this.toasts, { id, tone, title, detail, action, ...extra }].slice(-MAX_TOASTS);
    if (tone !== 'bad' && !extra.stays) setTimeout(() => this.dismiss(id), action ? UNDO_TOAST_MS : TOAST_MS);
  }

  dismiss(id: number) {
    this.toasts = this.toasts.filter((t) => t.id !== id);
  }

  /**
   * Shows a failure as what was being done, then what went wrong in plain words.
   * The core's own message stays one press away under Copy details.
   */
  fail(error: unknown, title = 'Something went wrong') {
    const explained = explain(error);
    if (explained.code === 'cancelled') return;
    if (explained.code === 'network') this.unreachable = true;
    const action = explained.code === 'sign_in_required' ? { label: 'Sign in', run: () => this.askToSignIn() } : undefined;
    // Without a sentence of its own, the core's message is the explanation, and it's written for people.
    const technical = !explained.complete && explained.sentence ? explained.technical : undefined;
    const detail = explained.sentence || asSentence(explained.technical);
    this.toast('bad', title, detail || undefined, action, { technical, details: report(title, explained) });
  }

  /** Adds the player's starter mods to a new instance and says what was left out. */
  async addStarters(instance: string) {
    try {
      const { added, skipped } = await api.addStarters(instance);
      await Promise.all([this.refresh(), this.loadInstalled(instance)]);
      this.contentTick++;
      const missing = skipped.filter((item) => !item.reason).map((item) => item.title);
      const absent = missing.length ? `No version for this instance: ${missing.join(', ')}` : undefined;
      if (added.length) this.toast('good', added.length === 1 ? `Added the starter mod ${added[0]}` : `Added ${added.length} starter mods`, absent);
      else if (missing.length) this.toast('info', 'None of your starter mods have a version for this instance', missing.join(', '));
      for (const item of skipped.filter((item) => item.reason).slice(0, 3)) this.toast('bad', `Could not add ${item.title}`, item.reason ?? undefined);
    } catch (error) {
      this.fail(error, 'Could not add starter mods');
    }
  }

  /** The listed server being got ready to join, if any. */
  joiningServer = $state<string | null>(null);

  /**
   * Joins a listed server: the instance made for it last time, or a new one the
   * first time, then straight into the server. A pack that wants files fetched
   * by hand opens its instance instead, where those are listed.
   */
  async joinServer(server: { id: string; name: string }) {
    if (this.joiningServer) return;
    // Asked first, so nobody waits through a whole modpack download to hear it.
    if (!this.activeAccount) {
      this.askToSignIn(`Sign in to join ${server.name}.`);
      return;
    }
    this.joiningServer = server.id;
    try {
      const ready = await api.serverInstance(server.id);
      await this.refresh();
      if (ready.updated) this.changed(ready.instance.id, `Updated ${ready.instance.name} for ${server.name}`, 'The server moved to a new version of its pack. You can undo this from Waymarks.');
      const join = () => this.play(ready.instance.id, { kind: 'server', address: ready.address });
      const waiting = ready.manual.length > 0;
      if (waiting) {
        this.open(ready.instance.id);
        this.toast('info', 'A few files need downloading by hand', `${server.name} needs them before you can join.`);
      }
      if (ready.unverified.length) {
        this.unverified = { instance: ready.instance.id, name: ready.instance.name, files: ready.unverified, updated: ready.updated, then: waiting ? undefined : join, plays: !waiting };
      } else if (!waiting) {
        await join();
      }
    } catch (error) {
      this.fail(error, `Could not join ${server.name}`);
    }
    this.joiningServer = null;
  }

  /** Opens the game in a new creative world with one mod and what it needs. */
  async tryMod(item: { source: ContentSource; id: string; title: string; icon?: string | null }, instance?: string) {
    if (this.gettingTry) return;
    // Asked first, so nobody waits through a download to hear it.
    if (!this.activeAccount) {
      this.askToSignIn(`Sign in to try ${item.title}.`);
      return;
    }
    this.gettingTry = { source: item.source, project: item.id, title: item.title, icon: item.icon, instance: instance || undefined };
    try {
      const made = await api.tryMod(this.gettingTry);
      await this.refresh();
      this.gettingTry = null;
      await this.play(made.id);
    } catch (error) {
      this.fail(error, `Could not try ${item.title}`);
      this.gettingTry = null;
      this.refresh().catch(() => {});
    }
  }

  /** The instance the time machine made for a version. */
  traveller(version: GameVersion): LibraryEntry | undefined {
    return this.library.find((entry) => entry.minecraft === version.id && entry.loader.kind === 'vanilla' && entry.name === versionName(version));
  }

  /** Plays a version from any year, in an instance of its own that's made the first time. */
  async travel(version: GameVersion) {
    if (this.travelling !== null) return;
    const name = versionName(version);
    if (!this.activeAccount) {
      this.askToSignIn(`Sign in to play ${name}.`);
      return;
    }
    this.travelling = version.id;
    try {
      let id = this.traveller(version)?.id;
      if (!id) {
        id = (await api.createInstance({ name, minecraft: version.id, loader: 'vanilla' })).id;
        await api.setInstanceGroup(id, 'Time machine');
        await this.refresh();
        // Sound, skins and sign-in stopped working in these long ago, and LegacyFix brings them back.
        if (this.entry(id)?.legacyFixes === false) await api.setLegacyFixes(id, true);
        await this.refresh();
      }
      await this.play(id);
    } catch (error) {
      this.fail(error, `Could not get ${name} ready`);
    } finally {
      this.travelling = null;
    }
  }

  /** Puts a mod that was tried into one of the player's instances. */
  async addTried(id: string, to: string) {
    const title = this.entry(id)?.trying?.title ?? 'that mod';
    try {
      const mark = await api.addTried(id, to);
      await Promise.all([this.refresh(), this.loadInstalled(to)]);
      this.contentTick++;
      if (this.selected === id) this.selected = null;
      if (mark) this.changed(to, mark);
      else this.toast('info', `${this.entry(to)?.name ?? 'That instance'} already has ${title}`);
    } catch (error) {
      this.fail(error, `Could not install ${title}`);
    }
  }

  async keepTry(id: string) {
    try {
      const kept = await api.keepTry(id);
      await this.refresh();
      this.open(kept.id);
      this.toast('good', `${kept.name} is in your library now`);
    } catch (error) {
      this.fail(error);
    }
  }

  async tossTry(id: string) {
    const title = this.entry(id)?.trying?.title ?? 'the test';
    try {
      const tossed = await api.tossTry(id);
      if (this.selected === id) this.selected = null;
      await this.refresh();
      this.toast('info', `Threw away the test of ${title}`, undefined, { label: 'Undo', run: () => this.restore(tossed.id) });
    } catch (error) {
      this.fail(error);
    }
  }

  /** Brings back something deleted, wherever it was. */
  async restore(id: string) {
    try {
      const item = await api.restoreTrashed(id);
      await this.refresh();
      this.contentTick++;
      this.toast('good', `Restored ${item.name}`);
    } catch (error) {
      this.fail(error, 'Could not restore that');
    }
  }

  /** Instances on their way to starting, so a second press doesn't ask again. */
  private launching = new Set<string>();

  /** `asked` says the player already answered about an update. */
  async play(id: string, join?: Join, asked = false) {
    if (this.launching.has(id)) return;
    this.launching.add(id);
    if (!asked && (await this.hasSharedUpdate(id))) {
      this.launching.delete(id);
      this.sharedUpdate = { instance: id, play: true, join };
      return;
    }
    this.startingTry = this.trying?.id === id;
    // An instance made for a listed server goes straight into it, wherever Play is pressed.
    const server = this.entry(id)?.server;
    if (!join && server) join = { kind: 'server', address: server.address };
    try {
      await api.launch(id, join);
    } catch (error) {
      const code = (error as ApiError)?.code;
      if (code === 'sign_in_required') this.askToSignIn('Sign in to play. You need a Microsoft account that owns Minecraft: Java Edition.');
      else if (code === 'app_not_approved') {
        this.toast('info', 'Sign-in is not available yet', 'Waymark Launcher is waiting on Mojang to approve it for Minecraft sign-in.');
      } else this.fail(error, 'The game could not start');
    } finally {
      this.launching.delete(id);
      if (this.trying?.id === id) {
        await this.refresh().catch(() => {});
        this.startingTry = false;
      }
    }
  }

  async stop(id: string) {
    try {
      await api.stopGame(id);
    } catch (error) {
      this.fail(error);
    }
  }
}

export const app = new AppState();

export async function showWindow() {
  if (!inTauri) return;
  const { getCurrentWindow } = await import('@tauri-apps/api/window');
  await getCurrentWindow().show();
}

<script lang="ts">
  import { onDestroy, tick, untrack } from 'svelte';
  import InstanceGameSettings from '../components/InstanceGameSettings.svelte';
  import Modal from '../components/Modal.svelte';
  import SandboxChoices from '../components/SandboxChoices.svelte';
  import SettingsLayout from '../components/SettingsLayout.svelte';
  import { api, openFolder, pickFolder } from '../lib/api';
  import type { LaunchCommand, LibraryEntry, SandboxSettings } from '../lib/api';
  import { number } from '../lib/format';
  import { app } from '../lib/state.svelte';

  let { entry }: { entry: LibraryEntry } = $props();

  const FOLDERS = [
    { id: 'resourcepacks', label: 'Resource packs' },
    { id: 'shaderpacks', label: 'Shader packs' },
    { id: 'screenshots', label: 'Screenshots' },
  ];

  const original = untrack(() => entry);
  /** What the form last matched on disk: when it opened, then after each save. */
  let base: LibraryEntry = original;
  let name = $state(original.name);
  let memory = $state(original.memoryMb ?? 4096);
  let useDefaultMemory = $state(original.memoryMb === undefined);
  let javaPath = $state(original.javaPath ?? '');
  let jvmArgs = $state((original.jvmArgs ?? []).join(' '));
  let width = $state(original.width ? String(original.width) : '');
  let height = $state(original.height ? String(original.height) : '');
  let fullscreen = $state(original.fullscreen ?? false);
  let env = $state((original.env ?? []).map(([key, value]) => `${key}=${value}`).join('\n'));
  let preLaunch = $state(original.preLaunch ?? '');
  let wrapper = $state(original.wrapper ?? '');
  let postExit = $state(original.postExit ?? '');
  let keepOwn = $state(original.keepsOwnSettings ?? false);
  /** Its own sandbox choices, or null while it follows Settings. */
  let sandbox = $state<SandboxSettings | null>(original.sandbox ? ($state.snapshot(original.sandbox) as SandboxSettings) : null);
  /** What Settings says, which an instance's own choices start from. */
  let usualSandbox: SandboxSettings = { mode: 'never', network: true, downloads: false, documents: false, folders: [] };
  /** Whether game settings are shared, which is when keeping its own means anything. */
  let sharing = $state(false);
  api.settings().then((found) => {
    sharing = found.shareSettings;
    usualSandbox = found.sandbox;
  }, () => {});
  let confirming = $state(false);
  let copyFrom = $state('');
  let exporting = $state(false);

  const others = $derived(app.library.filter((other) => other.id !== entry.id));
  const shared = $derived(new Set(entry.shared ?? []));

  function parseEnv(text: string): [string, string][] {
    return text
      .split('\n')
      .map((line) => line.trim())
      .filter((line) => line.includes('='))
      .map((line) => [line.slice(0, line.indexOf('=')).trim(), line.slice(line.indexOf('=') + 1)]);
  }

  /** What each field shows for an instance. */
  const shows = (from: LibraryEntry) => ({
    name: from.name,
    memory: from.memoryMb ?? 4096,
    useDefaultMemory: (from.memoryMb ?? null) === null,
    javaPath: from.javaPath ?? '',
    jvmArgs: (from.jvmArgs ?? []).join(' '),
    width: from.width ? String(from.width) : '',
    height: from.height ? String(from.height) : '',
    fullscreen: from.fullscreen ?? false,
    env: (from.env ?? []).map(([key, value]) => `${key}=${value}`).join('\n'),
    preLaunch: from.preLaunch ?? '',
    wrapper: from.wrapper ?? '',
    postExit: from.postExit ?? '',
    keepOwn: from.keepsOwnSettings ?? false,
    sandbox: JSON.stringify(from.sandbox ?? null),
  });

  /**
   * Takes what's saved as the new starting point. Fields the player hasn't touched
   * show it too: left on the old value, they'd look like edits and undo it on the next save.
   */
  function rebase(id: string) {
    const saved = app.library.find((other) => other.id === id);
    if (!saved) return;
    const [was, now] = [shows(base), shows(saved)];
    base = saved;
    const settled = values() === savedValues;
    if (name === was.name) name = now.name;
    if (useDefaultMemory === was.useDefaultMemory && (useDefaultMemory || memory === was.memory)) {
      useDefaultMemory = now.useDefaultMemory;
      memory = now.memory;
    }
    if (javaPath === was.javaPath) javaPath = now.javaPath;
    if (jvmArgs === was.jvmArgs) jvmArgs = now.jvmArgs;
    if (width === was.width) width = now.width;
    if (height === was.height) height = now.height;
    if (fullscreen === was.fullscreen) fullscreen = now.fullscreen;
    if (env === was.env) env = now.env;
    if (preLaunch === was.preLaunch) preLaunch = now.preLaunch;
    if (wrapper === was.wrapper) wrapper = now.wrapper;
    if (postExit === was.postExit) postExit = now.postExit;
    if (keepOwn === was.keepOwn) keepOwn = now.keepOwn;
    if (JSON.stringify(sandbox) === was.sandbox) sandbox = JSON.parse(now.sandbox);
    if (settled) savedValues = values();
  }

  async function unlink() {
    try {
      await api.updateInstance(entry.id, { server: null });
      await app.refresh();
      rebase(entry.id);
      app.toast('good', 'Server unlinked');
    } catch (error) {
      app.fail(error, 'Could not save');
    }
  }

  /**
   * What this form shows came from when it opened or last saved. Something outside Waymark can
   * change the instance meanwhile, like an installer adding a pre-launch command,
   * so a field this form didn't change keeps whatever is saved now.
   */
  function unlessChanged<T>(mine: T, opened: T, saved: T): T {
    return JSON.stringify(mine) === JSON.stringify(opened) ? saved : mine;
  }

  /** Everything the form holds, to tell whether there's anything left to save. */
  function values(): string {
    return JSON.stringify([name, useDefaultMemory ? null : memory, javaPath, jvmArgs, width, height, fullscreen, env, preLaunch, wrapper, postExit, keepOwn, sandbox]);
  }

  let savedValues = $state(values());
  const dirty = $derived(values() !== savedValues);
  /** Set once the instance is deleted, so leaving doesn't try to save it. */
  let gone = false;

  async function save(event: SubmitEvent) {
    event.preventDefault();
    await persist();
  }

  // Leaving with changes saves them, as the other launchers do, rather than dropping them.
  onDestroy(() => {
    if (dirty && !gone) persist();
  });

  async function persist() {
    const id = original.id;
    const fallbackName = original.name;
    const snapshot = values();
    try {
      await app.refresh();
      const saved = app.library.find((other) => other.id === id) ?? original;
      const field = <T,>(mine: T, read: (from: LibraryEntry) => T) => unlessChanged(mine, read(base), read(saved));
      await api.updateInstance(id, {
        name: field(name.trim() || fallbackName, (from) => from.name),
        memoryMb: field(useDefaultMemory ? null : memory, (from) => from.memoryMb ?? null),
        javaPath: field(javaPath.trim() || null, (from) => from.javaPath ?? null),
        jvmArgs: field(jvmArgs.trim() ? jvmArgs.trim().split(/\s+/) : [], (from) => from.jvmArgs ?? []),
        keepsOwnSettings: field(keepOwn, (from) => from.keepsOwnSettings ?? false),
        options: {
          width: field(Number(width) || null, (from) => from.width ?? null),
          height: field(Number(height) || null, (from) => from.height ?? null),
          fullscreen: field(fullscreen, (from) => from.fullscreen ?? false),
          env: field(parseEnv(env), (from) => from.env ?? []),
          preLaunch: field(preLaunch.trim() || null, (from) => from.preLaunch ?? null),
          wrapper: field(wrapper.trim() || null, (from) => from.wrapper ?? null),
          postExit: field(postExit.trim() || null, (from) => from.postExit ?? null),
          sandbox: field($state.snapshot(sandbox) as SandboxSettings | null, (from) => from.sandbox ?? null),
        },
      });
      await app.refresh();
      savedValues = snapshot;
      rebase(id);
      app.toast('good', 'Settings saved');
    } catch (error) {
      app.fail(error, 'Could not save');
    }
  }

  async function setShared(folder: string, box: HTMLInputElement) {
    try {
      await api.setFolderShared(entry.id, folder, box.checked);
      await app.refresh();
    } catch (error) {
      box.checked = shared.has(folder);
      app.fail(error, 'Could not change that folder');
    }
  }

  async function setLegacyFixes(on: boolean) {
    try {
      await api.setLegacyFixes(entry.id, on);
      await app.refresh();
    } catch (error) {
      app.fail(error, 'Could not change LegacyFix');
    }
  }

  let command = $state<LaunchCommand | null>(null);
  let writingCommand = $state(false);

  async function showCommand() {
    writingCommand = true;
    try {
      command = await api.launchCommand(entry.id);
    } catch (error) {
      app.fail(error, 'Could not write out the launch command');
    }
    writingCommand = false;
  }

  /** Quotes a part a shell would split, so the text reads the way it runs. */
  const quoted = (part: string) => (part === '' || /[\s"]/.test(part) ? `"${part.replaceAll('"', '\\"')}"` : part);

  /** Variables first, then the program and one argument a line. */
  const commandText = $derived.by(() => {
    if (!command) return '';
    const variables = command.env.map(([key, value]) => `${key}=${quoted(value)}`);
    const [program, ...rest] = [...command.wrapper, command.java, ...command.args].map(quoted);
    return [`cd ${quoted(command.folder)}`, ...variables, '', program, ...rest.map((part) => `  ${part}`)].join('\n');
  });

  async function copyCommand() {
    await navigator.clipboard.writeText(commandText);
    app.toast('good', 'Launch command copied');
  }

  async function copySettings() {
    const source = app.entry(copyFrom);
    try {
      const mark = await api.copySettings(copyFrom, entry.id);
      app.contentTick++;
      await app.refresh();
      const title = `Copied settings from ${source?.name ?? 'that instance'}`;
      app.changed(entry.id, mark ?? title, undefined, title);
      copyFrom = '';
    } catch (error) {
      app.fail(error, 'Could not copy settings');
    }
  }

  let repairing = $state(false);

  async function repair() {
    repairing = true;
    await app.repair(entry.id);
    repairing = false;
  }

  async function exportServer() {
    const folder = await pickFolder();
    if (!folder) return;
    exporting = true;
    try {
      const result = await api.exportServer(entry.id, folder);
      const left = result.skipped.length;
      const detail = left === 1 ? '1 client-only mod left out.' : left ? `${left} client-only mods left out.` : undefined;
      app.toast('good', 'Server folder created', detail);
      await openFolder(result.folder);
    } catch (error) {
      app.fail(error, 'Could not export the server');
    }
    exporting = false;
  }

  async function remove() {
    gone = true;
    try {
      const item = await api.deleteInstance(entry.id);
      await app.refresh();
      app.selected = null;
      app.toast('good', `Deleted ${entry.name}`, undefined, { label: 'Undo', run: () => app.restore(item.id) });
    } catch (error) {
      gone = false;
      app.fail(error, 'Could not delete this instance');
    }
  }

  const SECTIONS = [
    { id: 'general', label: 'General' },
    { id: 'launching', label: 'Launching' },
    { id: 'game', label: 'Game settings' },
    { id: 'sandbox', label: 'Sandbox' },
    { id: 'sharing', label: 'Sharing' },
    { id: 'server', label: 'Server' },
    { id: 'delete', label: 'Delete instance' },
  ];
  let section = $state('general');

  // Arriving from the crash dialog puts the cursor on the setting it was about,
  // whether settings open for it or were open already. Both live under General.
  $effect(() => {
    const wanted = app.focusField;
    if (!wanted) return;
    untrack(() => {
      app.focusField = null;
      section = 'general';
    });
    tick().then(() => {
      const field = document.getElementById(wanted === 'memory' ? 'memory-default' : wanted);
      field?.scrollIntoView({ block: 'center' });
      field?.focus();
    });
  });
</script>

{#snippet saveRow()}
  <div class="save">
    <button class="btn primary">Save</button>
    {#if dirty}<span class="faint small">Unsaved changes. Leaving this page saves them.</span>{/if}
  </div>
{/snippet}

<SettingsLayout title="Settings" sections={SECTIONS} bind:selected={section}>
  {#if section === 'general'}
    <h1 class="section-title">General</h1>
    <form onsubmit={save}>
      <div class="group">
        <div class="form-row">
          <label for="instance-name">Name</label>
          <input id="instance-name" class="field" bind:value={name} />
        </div>
        <div class="form-row">
          <span class="form-label">Memory</span>
          <div>
            <label class="check"><input id="memory-default" type="checkbox" bind:checked={useDefaultMemory} /> Use the default from Settings</label>
            {#if !useDefaultMemory}
              <div class="slider">
                <input type="range" min="1024" max="32768" step="512" aria-label="Memory" bind:value={memory} />
                <span class="tabular">{number(memory / 1024, 1)} GB</span>
              </div>
            {/if}
          </div>
        </div>
        <div class="form-row">
          <label for="java">Java path</label>
          <div>
            <input id="java" class="field mono" bind:value={javaPath} />
            <p class="form-hint">Leave empty to use the version Mojang recommends for this release.</p>
          </div>
        </div>
        <div class="form-row">
          <label for="args">Java arguments</label>
          <input id="args" class="field mono" bind:value={jvmArgs} />
        </div>
        <div class="form-row">
          <span class="form-label">Game window</span>
          <div>
            <div class="size">
              <input class="field tabular" inputmode="numeric" placeholder="Width" aria-label="Window width" disabled={fullscreen} bind:value={width} />
              <span class="faint">by</span>
              <input class="field tabular" inputmode="numeric" placeholder="Height" aria-label="Window height" disabled={fullscreen} bind:value={height} />
            </div>
            <label class="check"><input type="checkbox" bind:checked={fullscreen} /> Start in fullscreen</label>
          </div>
        </div>
      </div>
      {@render saveRow()}
    </form>
    <h2 class="group-title">Repair</h2>
    <div class="group">
      <div class="lone">
        <p class="form-hint first">Checks every game file and mod, and downloads the damaged ones again. Your worlds and settings aren't touched.</p>
        <button type="button" class="btn after" disabled={repairing || entry.running} title={entry.running ? 'Close the game first.' : undefined} onclick={repair}>{repairing ? 'Checking files' : 'Repair'}</button>
      </div>
    </div>
  {:else if section === 'launching'}
    <h1 class="section-title">Launching</h1>
    <form onsubmit={save}>
      <div class="group">
        <div class="form-row">
          <label for="env">Environment variables</label>
          <div>
            <textarea id="env" class="field mono area" rows="3" placeholder="NAME=value" bind:value={env}></textarea>
            <p class="form-hint">One on each line.</p>
          </div>
        </div>
        <div class="form-row">
          <label for="pre-launch">Before launching</label>
          <input id="pre-launch" class="field mono" bind:value={preLaunch} />
        </div>
        <div class="form-row">
          <label for="wrapper">Wrapper command</label>
          <div>
            <input id="wrapper" class="field mono" bind:value={wrapper} />
            <p class="form-hint">Runs the game through another program, like mangohud.</p>
          </div>
        </div>
        <div class="form-row">
          <label for="post-exit">After the game closes</label>
          <div>
            <input id="post-exit" class="field mono" bind:value={postExit} />
            <p class="form-hint">Only run commands you trust. They can read INST_NAME, INST_DIR, INST_MC_DIR, INST_MC_VER and INST_JAVA.</p>
          </div>
        </div>
      </div>
      {@render saveRow()}
    </form>
    <h2 class="group-title">Launch command</h2>
    <div class="group">
      <div class="lone">
        <p class="form-hint first">The full command Play runs. Missing game files download first.</p>
        <button type="button" class="btn after" disabled={writingCommand} onclick={showCommand}>{writingCommand ? 'Writing it out' : 'Show the launch command'}</button>
      </div>
    </div>
    {#if entry.legacyFixes !== undefined}
      <h2 class="group-title">Old version fixes</h2>
      <div class="group">
        <div class="lone">
          <label class="check"><input type="checkbox" checked={entry.legacyFixes} onchange={(event) => setLegacyFixes(event.currentTarget.checked)} /> Run with LegacyFix</label>
          <p class="form-hint">Brings back skins and fixes bugs on modern computers. Not allowed by speedrun.com's rules.</p>
        </div>
      </div>
    {/if}
  {:else if section === 'game'}
    <h1 class="section-title">Game settings</h1>
    <InstanceGameSettings {entry} />
  {:else if section === 'sandbox'}
    <h1 class="section-title">Sandbox</h1>
    <form onsubmit={save}>
      <div class="group">
        <div class="lone">
          <label class="check">
            <input type="checkbox" checked={!sandbox} onchange={(event) => (sandbox = event.currentTarget.checked ? null : structuredClone(usualSandbox))} />
            Use the default from Settings
          </label>
        </div>
        {#if sandbox}<SandboxChoices bind:value={sandbox} />{/if}
      </div>
      {@render saveRow()}
    </form>
  {:else if section === 'sharing'}
    <h1 class="section-title">Sharing</h1>
    {#if sharing}
      <form onsubmit={save}>
        <div class="group">
          <div class="lone">
            <label class="check"><input type="checkbox" bind:checked={keepOwn} /> Keep this instance's own game settings</label>
            <p class="form-hint">This instance keeps its own keybinds, video and other options.</p>
          </div>
        </div>
        {@render saveRow()}
      </form>
    {/if}
    <h2 class="group-title">Shared folders</h2>
    <div class="group">
      <div class="lone">
        {#each FOLDERS as folder (folder.id)}
          <label class="check">
            <input type="checkbox" checked={shared.has(folder.id)} onchange={(event) => setShared(folder.id, event.currentTarget)} />
            {folder.label}
          </label>
        {/each}
        <p class="form-hint">Turning this off gives this instance its own copy.</p>
      </div>
    </div>
    {#if others.length}
      <h2 class="group-title">Copy settings from</h2>
      <div class="group">
        <div class="lone">
          <div class="line">
            <select id="copy-from" class="field" aria-label="Copy settings from" bind:value={copyFrom}>
              <option value="">Choose an instance</option>
              {#each others as other (other.id)}<option value={other.id}>{other.name}</option>{/each}
            </select>
            <button class="btn" disabled={!copyFrom} onclick={copySettings}>Copy</button>
          </div>
          <p class="form-hint">Copies game options and keybinds. This leaves a waymark, so it can be undone.</p>
        </div>
      </div>
    {/if}
  {:else if section === 'server'}
    <h1 class="section-title">Server</h1>
    {#if entry.server}
      <div class="group">
        <div class="lone">
          <p class="linked"><span class="name">{entry.server.name}</span> <span class="faint mono">{entry.server.address}</span></p>
          <p class="form-hint">Play joins this server directly.</p>
          <button type="button" class="btn after" onclick={unlink}>Stop joining it on Play</button>
        </div>
      </div>
    {/if}
    <div class="group">
      <div class="lone">
        <button class="btn" disabled={exporting} onclick={exportServer}>{exporting ? 'Exporting' : 'Export as a server'}</button>
        <p class="form-hint">A server folder with your mods and configs, minus client-only mods. You accept the Minecraft EULA on first run.</p>
      </div>
    </div>
  {:else if section === 'delete'}
    <h1 class="section-title">Delete instance</h1>
    <div class="group">
      <div class="lone">
        {#if confirming}
          <p class="confirm">This removes it from your library, with its worlds. You can restore it from Settings for 30 days.</p>
          <div class="line">
            <button class="btn" onclick={() => (confirming = false)}>Cancel</button>
            <button class="btn danger" onclick={remove}>Delete {entry.name}</button>
          </div>
        {:else}
          <p class="confirm">Deleting takes it out of your library, with its worlds. It stays in Settings for 30 days, so you can restore it.</p>
          <button class="btn danger" onclick={() => (confirming = true)}>Delete</button>
        {/if}
      </div>
    </div>
  {/if}
</SettingsLayout>

{#if command}
  <Modal title="How {entry.name} starts" width={720} onclose={() => (command = null)}>
    <p class="form-hint first">Your user folder is shown as ~, and the access token is left out.</p>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <pre class="mono command selectable" tabindex="0" aria-label="Launch command">{commandText}</pre>
    <div class="buttons">
      <button class="btn" onclick={() => (command = null)}>Close</button>
      <button class="btn primary" onclick={copyCommand}>Copy</button>
    </div>
  </Modal>
{/if}

<style>
  .lone { padding: 16px 0; }
  .first { margin-top: 0; }
  .command { max-height: 50vh; margin: 10px 0 0; padding: 8px 12px; overflow: auto; background: var(--control); clip-path: var(--stepped); font-size: var(--text-s); line-height: 1.5; }
  .command:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
  .buttons { display: flex; justify-content: flex-end; gap: 8px; margin-top: 12px; }
  .check { display: flex; align-items: center; gap: 8px; padding-top: 8px; }
  .lone > .check:first-child { padding-top: 0; }
  .linked .name { font-weight: 600; }
  .after { margin-top: 12px; }
  .size { display: flex; align-items: center; gap: 8px; }
  .size .field { width: 96px; }
  .area { height: auto; padding: 8px 12px; resize: vertical; }
  .line { display: flex; gap: 8px; }
  .slider { display: flex; align-items: center; gap: 12px; margin-top: 10px; }
  .slider input { flex: 1; }
  .slider span { width: 56px; text-align: right; }
  .confirm { margin-bottom: 12px; color: var(--text-2); }
  .save { display: flex; align-items: center; gap: 12px; margin-top: 12px; }
</style>

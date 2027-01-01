<script lang="ts">
  import { onDestroy, onMount, untrack } from 'svelte';
  import { api } from '../lib/api';
  import type { OptionNames, Settings, SharedSet, SharedSettings } from '../lib/api';
  import { GAME_LANGUAGE } from '../lib/game-options';
  import { currentLanguage } from '../lib/i18n';
  import { app } from '../lib/state.svelte';
  import GameOptions from './GameOptions.svelte';
  import Modal from './Modal.svelte';

  let { settings = $bindable(), onsave, onclose }: { settings: Settings; onsave: () => Promise<void>; onclose: () => void } = $props();

  let shared = $state<SharedSettings | null>(null);
  let problem = $state('');
  let fromId = $state('');
  let copying = $state(false);

  onMount(async () => {
    try {
      shared = await api.sharedSettings();
    } catch (error) {
      problem = (error as { message?: string })?.message ?? String(error);
    }
  });

  /** The game's words for each set, once they've been read. */
  let names = $state<Record<string, OptionNames>>({});
  $effect(() => {
    for (const { family } of shared?.sets ?? []) {
      if (untrack(() => names[family])) continue;
      names[family] = { words: {}, languages: [] };
      api.optionNames(null, family, GAME_LANGUAGE[currentLanguage()] ?? 'en_us').then(
        (found) => (names[family] = found),
        () => {},
      );
    }
  });

  let waiting: { family: SharedSet['family']; key: string; value: string }[] = [];
  let timer: ReturnType<typeof setTimeout> | undefined;

  function set(from: SharedSet, key: string, value: string) {
    for (const option of from.options) if (option.key === key) option.value = value;
    waiting = [...waiting.filter((each) => each.family !== from.family || each.key !== key), { family: from.family, key, value }];
    clearTimeout(timer);
    timer = setTimeout(send, 300);
  }

  async function send() {
    clearTimeout(timer);
    const changes = waiting;
    waiting = [];
    try {
      for (const family of new Set(changes.map((each) => each.family))) {
        await api.setSharedOptions(family, Object.fromEntries(changes.filter((each) => each.family === family).map(({ key, value }) => [key, value])));
      }
    } catch (error) {
      app.fail(error, 'Could not save');
    }
  }
  onDestroy(send);

  /** Starts the shared settings over from one instance's. */
  async function copyFrom(event: SubmitEvent) {
    event.preventDefault();
    const entry = app.library.find((each) => each.id === fromId);
    if (!entry) return;
    copying = true;
    try {
      shared = await api.shareSettingsFrom(entry.id);
      problem = '';
      app.toast('good', `Copied settings from ${entry.name}`);
    } catch (error) {
      app.fail(error, 'Could not copy those settings');
    }
    copying = false;
  }

  async function choose(key: string, on: boolean) {
    for (const each of shared?.sets ?? []) for (const option of each.options) if (option.key === key) option.shared = on;
    settings.sharedChoices = { ...settings.sharedChoices, [key]: on };
    await onsave();
  }
</script>

<Modal title="Shared game settings" width={720} {onclose}>
  <p class="muted intro">Ticked settings are the same in every instance. Changing one here changes it everywhere.</p>
  <form class="from" onsubmit={copyFrom}>
    <label for="shared-from">Copy from</label>
    <select id="shared-from" class="field" bind:value={fromId}>
      <option value="" disabled>Choose an instance</option>
      {#each app.library as entry (entry.id)}<option value={entry.id}>{entry.name}</option>{/each}
    </select>
    <button class="btn" disabled={!fromId || copying}>Use for all</button>
  </form>

  <div class="sets">
    {#if !shared}
      <p class="faint empty">{problem ? `Could not read the shared settings. ${problem}` : 'Loading'}</p>
    {:else if !shared.sets.length}
      <p class="faint empty">Nothing is shared yet.</p>
    {:else}
      {#each shared.sets as shownSet (shownSet.family)}
        <h3>{shownSet.label}</h3>
        {#if shownSet.from}<p class="faint small from-name">{`Started from ${shownSet.from}`}</p>{/if}
        <GameOptions
          options={shownSet.options}
          legacy={shownSet.family === 'legacy'}
          words={names[shownSet.family]?.words ?? {}}
          languages={names[shownSet.family]?.languages ?? []}
          onset={(key, value) => set(shownSet, key, value)}
          onshare={choose}
        />
      {/each}
    {/if}
  </div>

  <div class="actions">
    <button class="btn primary" onclick={onclose}>Done</button>
  </div>
</Modal>

<style>
  .intro { margin: 0 0 10px; }
  .from { display: flex; gap: 8px; align-items: center; margin-bottom: 10px; }
  .from select { flex: 1; min-width: 0; }
  .sets { height: 460px; margin: 10px -4px 0; padding: 0 4px; overflow-y: auto; border-top: 1px solid var(--line); }
  .empty { padding: 14px 0; }
  h3 { margin: 14px 0 2px; font-size: var(--text-m); }
  .from-name { margin-bottom: 10px; }
  .actions { display: flex; justify-content: flex-end; padding-top: 12px; }
</style>

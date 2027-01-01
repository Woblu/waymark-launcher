<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { api } from '../lib/api';
  import type { GameOptions as Loaded, LibraryEntry, OptionNames } from '../lib/api';
  import { GAME_LANGUAGE } from '../lib/game-options';
  import { currentLanguage } from '../lib/i18n';
  import { app } from '../lib/state.svelte';
  import GameOptions from './GameOptions.svelte';

  let { entry }: { entry: LibraryEntry } = $props();

  /** A slider sends a value for every step it passes, so they go out together. */
  const SAVE_AFTER = 300;

  const id = untrack(() => entry.id);
  let loaded = $state<Loaded | null>(null);
  let problem = $state('');
  let names = $state<OptionNames>({ words: {}, languages: [] });
  let waiting: Record<string, string> = {};
  let timer: ReturnType<typeof setTimeout> | undefined;

  const running = $derived(entry.running);

  async function load() {
    try {
      loaded = await api.gameOptions(id);
      problem = '';
    } catch (error) {
      problem = (error as { message?: string })?.message ?? String(error);
    }
  }

  // Again once the game closes, since that's when it writes down what changed.
  $effect(() => {
    if (!running) load();
  });
  api.optionNames(id, null, GAME_LANGUAGE[currentLanguage()] ?? 'en_us').then(
    (found) => (names = found),
    () => {},
  );

  function set(key: string, value: string) {
    if (!loaded) return;
    loaded.options = loaded.options.map((option) => (option.key === key ? { ...option, value } : option));
    waiting[key] = value;
    clearTimeout(timer);
    timer = setTimeout(save, SAVE_AFTER);
  }

  async function save() {
    clearTimeout(timer);
    const changes = waiting;
    waiting = {};
    if (!Object.keys(changes).length) return;
    try {
      await api.setGameOptions(id, changes);
    } catch (error) {
      app.fail(error, 'Could not save');
      load();
    }
  }

  onDestroy(save);
</script>

{#if running}
  <div class="group"><p class="muted">Close the game to change its settings here. It saves its own when it closes.</p></div>
{:else if problem}
  <div class="group"><p class="muted">{problem}</p></div>
{:else if loaded && !loaded.options.length}
  <div class="group"><p class="muted">Play this instance once and its settings show up here.</p></div>
{:else if loaded}
  {#if loaded.options.some((option) => option.shared)}
    <p class="muted about">Settings with a link are shared, so changing one changes it in your other instances too.</p>
  {/if}
  <GameOptions options={loaded.options} legacy={loaded.legacy} words={names.words} languages={names.languages} onset={set} />
{/if}

<style>
  .about { margin-bottom: 12px; }
</style>

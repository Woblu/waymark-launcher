<script lang="ts">
  // Where a search for a crashing mod is up to, and what it found.
  import { api } from '../lib/api';
  import { asSentence } from '../lib/errors';
  import { app } from '../lib/state.svelte';
  import CrashMods from './CrashMods.svelte';

  let { id }: { id: string } = $props();

  const search = $derived(app.crashSearches[id]);
  let stopping = $state(false);
  /** The result that had something else done about it since, so what it says is out of date. */
  let handled = $state<unknown>(null);
  const changed = $derived(!!search && handled === search);

  async function stop() {
    stopping = true;
    await api.cancelCheck(id).catch((error) => app.fail(error));
    stopping = false;
  }

  function done() {
    delete app.crashSearches[id];
  }

  function play() {
    done();
    void app.play(id);
  }
</script>

{#if search === 'running'}
  <div class="notice">
    <span>
      <strong>Looking for the mod that crashes.</strong>
      The game is being started out of sight with different mods on. This can take several minutes, and your worlds aren't touched.
    </span>
    <button class="btn" disabled={stopping} onclick={stop}>{stopping ? 'Stopping' : 'Stop'}</button>
  </div>
{:else if search?.result === 'found'}
  <div class="notice found">
    <div class="line">
      <span>
        <strong>{search.mods.length === 1 ? 'This mod stops the game from starting.' : 'These mods stop the game from starting.'}</strong>
        {#if changed}
          <span>Try the game to see whether that fixed it.</span>
        {:else if search.switchedOff}
          <span>{search.mods.length === 1 ? "It's turned off now, and the game starts without it." : "They're turned off now, and the game starts without them."}</span>
          {#if search.needingThem.length}<span>{`Turned off with it, because they need it: ${search.needingThem.map((mod) => mod.name).join(', ')}.`}</span>{/if}
        {:else}
          <span>You changed this instance during the search, so nothing was turned off.</span>
        {/if}
      </span>
      <button class="btn" onclick={done}>Done</button>
      {#if search.switchedOff || changed}<button class="btn primary" onclick={play}>Play</button>{/if}
    </div>
    {#key search}<CrashMods {id} mods={search.mods} off={search.switchedOff} needing={search.needingThem} onfixed={() => (handled = search)} />{/key}
  </div>
{:else if search}
  <div class="notice">
    <span>
      {#if search.result === 'startsFine'}
        <strong>The game starts with all your mods on.</strong>
        <span>So this crash happens later, while playing. If it keeps happening, the crash report is in Logs.</span>
      {:else if search.result === 'notAMod'}
        <strong>A mod isn't the cause.</strong>
        <span>The game crashes with every mod off too.</span>
        {#if search.reason}<span>{asSentence(search.reason)}</span>{/if}
      {:else if search.result === 'unavailable'}
        <strong>This only works on Windows for now.</strong>
      {:else}
        <strong>Couldn't tell which mod it is.</strong>
        <span>The game closed without saying why, or took too long to start. Your mods are as they were.</span>
      {/if}
    </span>
    <button class="btn" onclick={done}>Done</button>
  </div>
{/if}

<style>
  .notice { flex: none; margin: 10px var(--gutter) 0; }
  .found { display: block; padding: 12px 10px 12px 14px; }
  .line { display: flex; align-items: center; gap: 8px; margin-bottom: 10px; }
  .line > span { flex: 1; min-width: 0; }
</style>

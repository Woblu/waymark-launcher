<script lang="ts">
  import { Plus, RotateCcw, Square, Trash2 } from '@lucide/svelte';
  import { loaderName, opensWorlds } from '../lib/format';
  import { app } from '../lib/state.svelte';

  const entry = $derived(app.trying);
  const about = $derived(app.gettingTry ?? entry?.trying);
  /** The player's own instance, if what was tried runs on it as it is. */
  const into = $derived.by(() => {
    const own = entry?.trying?.instance ? app.entry(entry.trying.instance) : undefined;
    return own && entry && own.minecraft === entry.minecraft && own.loader.kind === entry.loader.kind ? own : undefined;
  });
  let busy = $state(false);

  async function end(how: (id: string) => Promise<void>) {
    if (!entry) return;
    busy = true;
    await how(entry.id);
    busy = false;
  }
</script>

{#if about}
  <section class="try" aria-label="Trying a mod">
    <span class="icon">{#if about.icon}<img src={about.icon} alt="" />{:else}{about.title.charAt(0).toUpperCase()}{/if}</span>
    <div class="text">
      <p class="name truncate">Trying <span class="selectable">{about.title}</span></p>
      <p class="sub truncate">
        {#if app.gettingTry || !entry}
          Getting it ready. The game opens in a new creative world.
        {:else if app.startingTry}
          Starting the game
        {:else if entry.running}
          {opensWorlds(entry.minecraft) ? 'Close the game when you have seen enough.' : 'Its world is under Singleplayer. Close the game when you have seen enough.'}
        {:else}
          <span>{loaderName(entry.loader.kind)} {entry.minecraft}</span> · <span>Keep it, or throw the test away?</span>
        {/if}
      </p>
    </div>
    {#if entry?.running}
      <button class="btn" onclick={() => app.stop(entry.id)}><Square size={12} fill="currentColor" /> Stop</button>
    {:else if entry && !app.gettingTry && !app.startingTry}
      <button class="btn" disabled={busy} onclick={() => end((id) => app.tossTry(id))}><Trash2 size={15} /> Throw away</button>
      <button class="btn" disabled={busy} onclick={() => app.play(entry.id)}><RotateCcw size={15} /> Play again</button>
      <button class="btn" class:primary={!into} disabled={busy} onclick={() => end((id) => app.keepTry(id))}>Keep as an instance</button>
      {#if into}
        <button class="btn primary" disabled={busy} onclick={() => end((id) => app.addTried(id, into.id))}><Plus size={16} /> Add to {into.name}</button>
      {/if}
    {/if}
  </section>
{/if}

<style>
  .try { flex: none; display: flex; align-items: center; gap: 8px; height: var(--trybar); padding: 0 var(--gutter); background: var(--raised); }
  .icon { flex: none; display: grid; place-items: center; overflow: hidden; width: 36px; height: 36px; margin-right: 4px; background: var(--control); color: var(--text-2); font-weight: 700; clip-path: var(--stepped); }
  .icon img { width: 100%; height: 100%; object-fit: cover; }
  .text { flex: 1; min-width: 0; }
  .name { font-weight: 650; }
  .sub { color: var(--text-2); font-size: var(--text-xs); }
  .btn { flex: 0 1 auto; min-width: 0; }
</style>

<script lang="ts">
  // The mods a crash came down to, each with the quickest ways to be rid of it.
  import { api, iconUrl } from '../lib/api';
  import type { CrashMod } from '../lib/api';
  import { app } from '../lib/state.svelte';

  interface Props {
    id: string;
    mods: CrashMod[];
    /** They're switched off already, along with the mods in `needing`. */
    off?: boolean;
    needing?: CrashMod[];
    /** Something was changed, so the game is worth trying again. */
    onfixed?: () => void;
  }

  let { id, mods, off = false, needing = [], onfixed }: Props = $props();

  type Done = { state: 'off'; others: CrashMod[] } | { state: 'back' };

  let done = $state<Record<string, Done>>({});
  let busy = $state(false);
  const running = $derived(app.entry(id)?.running ?? false);

  const isOff = (mod: CrashMod) => (done[mod.hash]?.state ?? (off ? 'off' : '')) === 'off';

  async function turnOff(mod: CrashMod) {
    busy = true;
    try {
      const others = await api.turnOffCrashing(id, mod.hash);
      done[mod.hash] = { state: 'off', others };
      app.contentTick++;
      await app.refresh();
      onfixed?.();
    } catch (error) {
      app.fail(error, 'Could not turn that off');
    }
    busy = false;
  }

  async function goBack(mod: CrashMod) {
    busy = true;
    const was = done[mod.hash];
    const waiting = was?.state === 'off' ? was.others : needing;
    if (await app.goBackAVersion(id, mod.hash, waiting.map((other) => other.hash))) {
      done[mod.hash] = { state: 'back' };
      onfixed?.();
    }
    busy = false;
  }

  function status(mod: CrashMod): string {
    const now = done[mod.hash];
    if (now?.state === 'back') return `Back on ${mod.previous}`;
    if (!isOff(mod)) return mod.version ?? '';
    const others = now?.state === 'off' ? now.others.length : 0;
    if (!others) return 'Turned off';
    return others === 1 ? 'Turned off, with 1 mod that needs it' : `Turned off, with ${others} mods that need it`;
  }
</script>

<ul class="mods">
  {#each mods as mod (mod.hash)}
    {@const image = iconUrl(mod.icon ?? undefined)}
    <li>
      <span class="content-icon" aria-hidden="true">{#if image}<img src={image} alt="" />{:else}{mod.name.charAt(0)}{/if}</span>
      <span class="about">
        <span class="name truncate">{mod.name}</span>
        <span class="faint small truncate">{status(mod)}</span>
      </span>
      {#if mod.previous && done[mod.hash]?.state !== 'back'}
        <button class="btn" disabled={busy || running} title={running ? 'Close the game first.' : undefined} onclick={() => goBack(mod)}>{`Go back to ${mod.previous}`}</button>
      {/if}
      {#if !isOff(mod) && !done[mod.hash]}
        <button class="btn" disabled={busy || running} title={running ? 'Close the game first.' : undefined} onclick={() => turnOff(mod)}>Turn off</button>
      {/if}
    </li>
  {/each}
</ul>

<style>
  .mods { display: flex; flex-direction: column; gap: 8px; }
  li { display: flex; align-items: center; gap: 10px; min-width: 0; }
  .content-icon { flex: none; width: 36px; height: 36px; }
  .about { flex: 1; display: flex; flex-direction: column; min-width: 0; }
  .name { font-weight: 600; }
  .btn { flex: none; max-width: 220px; overflow: hidden; text-overflow: ellipsis; }
</style>

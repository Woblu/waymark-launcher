<script lang="ts">
  // The owner of a shared instance sent a new version. Shown when the player presses
  // Play, or looks at the update from the instance's page.
  import { api } from '../lib/api';
  import type { SharedPreview } from '../lib/api';
  import { app } from '../lib/state.svelte';
  import type { SharedUpdate } from '../lib/state.svelte';
  import Modal from './Modal.svelte';
  import SharedChanges from './SharedChanges.svelte';

  let { update }: { update: SharedUpdate } = $props();

  let preview = $state<SharedPreview | null>(null);
  let updating = $state(false);
  const entry = $derived(app.entry(update.instance));

  const close = () => (app.sharedUpdate = null);

  $effect(() => {
    const shared = entry?.sharing?.id;
    if (preview || !shared) return;
    api.sharedPreview(shared, update.instance).then((found) => (preview = found), (error) => {
      app.fail(error, 'Could not open the update');
      close();
    });
  });

  function skip() {
    const { instance, join } = update;
    close();
    void app.play(instance, join, true);
  }

  async function install() {
    const { instance, join, play } = update;
    updating = true;
    try {
      const report = await api.updatePack(instance);
      close();
      // Its unknown files were on show here, so they aren't asked about twice.
      await app.packUpdated(instance, { ...report, unverified: [] }, !play);
      if (play && !report.manual.length) await app.play(instance, join, true);
    } catch (error) {
      app.fail(error, 'Could not update it');
      updating = false;
    }
  }
</script>

<Modal title="There's an update" width={540} onclose={close}>
  {#if !preview}
    <p class="muted">Looking at what changed</p>
  {:else}
    <p>{`${preview.owner} sent version ${preview.revision} of ${entry?.name ?? preview.name}.`}</p>
    {#if entry && entry.minecraft !== preview.minecraft}<p class="muted">{`Minecraft goes from ${entry.minecraft} to ${preview.minecraft}, so check that your own mods still fit.`}</p>{/if}
    <SharedChanges changes={preview.changes} configs={preview.configs} />
    {#if preview.unknown.length}
      <p class="warning">{preview.unknown.length === 1 ? "1 new file isn't on a store, so nobody has scanned it. Only update if you trust whoever shared it." : `${preview.unknown.length} new files aren't on a store, so nobody has scanned them. Only update if you trust whoever shared it.`}</p>
    {/if}
    <p class="muted">Your own mods and edited files are kept, and you can undo it from Waymarks.</p>
  {/if}
  <div class="buttons">
    <button class="btn" disabled={updating} onclick={update.play ? skip : close}>{update.play ? 'Play without it' : 'Not now'}</button>
    <button class="btn primary" disabled={!preview || updating} onclick={install}>{updating ? 'Updating' : update.play ? 'Update and play' : 'Update'}</button>
  </div>
</Modal>

<style>
  .warning { margin-bottom: 12px; padding: 10px 12px; box-shadow: inset 3px 0 var(--warn); background: var(--raised); }
  .buttons { display: flex; justify-content: flex-end; gap: 8px; margin-top: 16px; }
</style>

<script lang="ts">
  // After a pack installs or updates: program files it carried itself instead of naming
  // them on Modrinth or CurseForge. Packs that carried malware hid it this way,
  // so the player looks before the first launch. Nothing has run yet.
  import Modal from './Modal.svelte';
  import { api } from '../lib/api';
  import { app } from '../lib/state.svelte';

  const SHOWN = 12;
  const pack = $derived(app.unverified);
  let deleting = $state(false);

  /** Closing leaves everything where it is, but only Keep starts the game. */
  function close() {
    app.unverified = null;
  }

  function keep() {
    const then = pack?.then;
    app.unverified = null;
    then?.();
  }

  async function undo() {
    if (!pack) return;
    const { instance } = pack;
    deleting = true;
    try {
      const update = (await api.trail(instance)).at(-1);
      app.unverified = null;
      if (update?.kind === 'update') await app.undo(instance, update);
      else app.showWaymarks(instance);
    } catch (error) {
      app.fail(error, "Couldn't undo that");
    } finally {
      deleting = false;
    }
  }

  async function remove() {
    if (!pack) return;
    // Clearing the dialog clears `pack` too, so keep what the messages need.
    const { instance, name } = pack;
    deleting = true;
    try {
      await api.deleteInstance(instance);
      app.unverified = null;
      app.go('library');
      await app.refresh();
      app.toast('good', `Deleted ${name}`);
    } catch (error) {
      app.fail(error, `Could not delete ${name}`);
    } finally {
      deleting = false;
    }
  }
</script>

{#if pack}
  <Modal title="Check this pack before playing" width={520} onclose={close}>
    <p class="name">{pack.name}</p>
    <p>
      {#if pack.updated}
        {pack.files.length === 1 ? 'This update brought a program file of its own.' : `This update brought ${pack.files.length} program files of its own.`}
      {:else}
        {pack.files.length === 1 ? 'This pack brought a program file of its own.' : `This pack brought ${pack.files.length} program files of its own.`}
      {/if}
    </p>
    <p class="muted">These didn't come from Modrinth or CurseForge, which scan the files they host. Packs that carried malware have hidden it this way. Nothing has run yet.</p>
    <ul class="files selectable mono">
      {#each pack.files.slice(0, SHOWN) as file (file)}<li>{file}</li>{/each}
      {#if pack.files.length > SHOWN}<li class="faint">and {pack.files.length - SHOWN} more</li>{/if}
    </ul>
    <p class="muted">Only keep it if you trust where the pack came from.</p>
    <div class="buttons">
      <span class="spacer"></span>
      {#if pack.updated}
        <button class="btn danger" disabled={deleting} onclick={undo}>Undo the update</button>
      {:else}
        <button class="btn danger" disabled={deleting} onclick={remove}>Delete instance</button>
      {/if}
      <button class="btn primary" disabled={deleting} onclick={keep}>{pack.plays ? 'Keep and play' : 'Keep'}</button>
    </div>
  </Modal>
{/if}

<style>
  .files { margin: 10px 0 12px; padding: 10px 12px; max-height: 220px; overflow: auto; background: var(--control); font-size: var(--text-s); list-style: none; }
  .files li { overflow-wrap: anywhere; }
  .buttons { display: flex; gap: 8px; margin-top: 16px; }
  .spacer { flex: 1; }
</style>

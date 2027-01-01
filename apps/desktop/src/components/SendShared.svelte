<script lang="ts">
  // The look before an instance is shared, or before an update goes out to the players in it.
  import { api } from '../lib/api';
  import type { LibraryEntry, SendPreview } from '../lib/api';
  import { bytes } from '../lib/format';
  import { app } from '../lib/state.svelte';
  import Modal from './Modal.svelte';
  import SharedChanges from './SharedChanges.svelte';

  let { entry, onclose }: { entry: LibraryEntry; onclose: () => void } = $props();

  let preview = $state<SendPreview | null>(null);
  let sending = $state(false);
  /** The player ticked or unticked a file, which is a change of its own. */
  let touched = $state(false);

  const chosen = $derived(preview?.configs.filter((file) => file.shared) ?? []);
  const nothing = $derived(!!preview && !preview.first && !preview.changes.length && !touched && !chosen.some((file) => file.changed));

  $effect(() => {
    api.sendPreview(entry.id).then((found) => (preview = found), (error) => {
      app.fail(error, 'Could not read this instance');
      onclose();
    });
  });

  function all(shared: boolean) {
    for (const file of preview?.configs ?? []) file.shared = shared;
    touched = true;
  }

  async function send() {
    if (!preview) return;
    sending = true;
    try {
      const { first } = preview;
      const leftOut = preview.configs.filter((file) => !file.shared).map((file) => file.path);
      const version = await api.sendShared(entry.id, leftOut);
      await Promise.all([app.refresh(), app.loadShared()]);
      app.toast('good', first ? `${entry.name} is ready to share` : `Sent version ${version}`, first ? 'Invite someone below.' : "Players are asked to update the next time they press Play.");
      onclose();
    } catch (error) {
      app.fail(error, 'Could not send it');
    }
    sending = false;
  }
</script>

<Modal title={entry.sharing ? 'Send an update' : 'Share this instance'} width={560} {onclose}>
  {#if !preview}
    <p class="muted">Looking at what's in it</p>
  {:else}
    {#if preview.changes.length}
      <SharedChanges changes={preview.changes} plain={preview.first} />
    {:else}
      <p class="muted">No mods or packs have changed since the last version.</p>
    {/if}

    {#if preview.custom.length}
      <p class="muted">{preview.custom.length === 1 ? "1 file isn't on Modrinth or CurseForge, so it's uploaded with the instance. Only share it if its author allows that." : `${preview.custom.length} files aren't on Modrinth or CurseForge, so they're uploaded with the instance. Only share them if their authors allow that.`}</p>
    {/if}

    {#if preview.configs.length}
      <details open={preview.first && preview.configs.length <= 6}>
        <summary>{`Settings files (${chosen.length} of ${preview.configs.length})`}</summary>
        <p class="form-hint">Some mods keep passwords or server addresses in these. Untick anything you want to keep to yourself.</p>
        <ul class="configs">
          {#each preview.configs as file (file.path)}
            <li>
              <label>
                <input type="checkbox" bind:checked={file.shared} onchange={() => (touched = true)} />
                <span class="selectable mono path truncate">{file.path}</span>
              </label>
              {#if file.changed && !preview.first}<span class="changed">Changed</span>{/if}
              <span class="faint small">{bytes(file.size)}</span>
            </li>
          {/each}
        </ul>
        <div class="both">
          <button class="btn" onclick={() => all(true)}>Tick all</button>
          <button class="btn" onclick={() => all(false)}>Untick all</button>
        </div>
      </details>
    {/if}
    <p class="muted">Your worlds, screenshots and accounts are never included.</p>
  {/if}
  <div class="buttons">
    <button class="btn" onclick={onclose}>Cancel</button>
    <button class="btn primary" disabled={!preview || sending || nothing} title={nothing ? 'Nothing has changed.' : undefined} onclick={send}>{sending ? 'Sending' : entry.sharing ? 'Send update' : 'Share'}</button>
  </div>
</Modal>

<style>
  details { margin: 12px 0; }
  summary { font-weight: 600; cursor: pointer; }
  .configs { margin: 8px 0; padding: 4px 12px; max-height: 220px; overflow: auto; background: var(--control); font-size: var(--text-s); list-style: none; }
  li { display: flex; align-items: center; gap: 10px; padding: 3px 0; }
  label { flex: 1; display: flex; align-items: center; gap: 8px; min-width: 0; cursor: pointer; }
  .path { min-width: 0; }
  .changed { flex: none; color: var(--info); font-size: var(--text-xs); }
  .both { display: flex; gap: 8px; }
  .buttons { display: flex; justify-content: flex-end; gap: 8px; margin-top: 16px; }
</style>

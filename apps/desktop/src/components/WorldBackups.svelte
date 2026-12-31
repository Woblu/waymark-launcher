<script lang="ts">
  // Zipped worlds of one instance: the ones the player made, the ones taken by
  // itself before playing with changed mods, and the ones the game made.
  import { Trash2 } from '@lucide/svelte';
  import Modal from './Modal.svelte';
  import { api } from '../lib/api';
  import type { WorldBackup } from '../lib/api';
  import { bytes, dateTime } from '../lib/format';
  import { app } from '../lib/state.svelte';

  let { id, backups, running, onclose }: { id: string; backups: WorldBackup[]; running: boolean; onclose: () => void } = $props();

  /** The backup being put back or deleted. */
  let busy = $state<string | null>(null);

  async function restore(backup: WorldBackup) {
    busy = backup.file;
    try {
      const { replaced } = await api.restoreBackup(id, backup.file);
      app.toast('good', `Restored ${backup.name}`, replaced ? 'The world it replaced is in Recently deleted, in Settings.' : undefined);
      app.contentTick++;
      onclose();
    } catch (error) {
      app.fail(error, 'Could not restore that');
    }
    busy = null;
  }

  async function remove(backup: WorldBackup) {
    busy = backup.file;
    try {
      const item = await api.deleteBackup(id, backup.file);
      app.contentTick++;
      app.toast('good', `Deleted a backup of ${backup.name}`, undefined, { label: 'Undo', run: () => app.restore(item.id) });
      if (backups.length === 1) onclose();
    } catch (error) {
      app.fail(error, 'Could not delete that backup');
    }
    busy = null;
  }
</script>

<Modal title="World backups" width={560} {onclose}>
  <p class="muted intro">Restoring puts a world back as it was then. The world it replaces goes to Recently deleted for 30 days.</p>
  <ul>
    {#each backups as backup (backup.file)}
      <li>
        <div class="text">
          <span class="name truncate">{backup.name}</span>
          <span class="faint small truncate"><span class="selectable">{dateTime(new Date(backup.at).toISOString())}</span> · <span>{bytes(backup.size)}</span>{#if backup.kind === 'automatic'}{' '}· <span>Automatic</span>{/if}</span>
        </div>
        <button class="btn" disabled={running || !!busy} title={running ? 'Close the game first.' : undefined} onclick={() => restore(backup)}>{busy === backup.file ? 'Working' : 'Restore'}</button>
        <button class="icon-button" aria-label="Delete this backup" title="Delete" disabled={!!busy} onclick={() => remove(backup)}><Trash2 size={15} /></button>
      </li>
    {/each}
  </ul>
</Modal>

<style>
  .intro { margin-bottom: 10px; }
  ul { max-height: 55vh; overflow-y: auto; border-top: 1px solid var(--line); }
  li { display: flex; align-items: center; gap: 8px; padding: 8px 0; border-bottom: 1px solid var(--line); }
  .text { display: flex; flex: 1; flex-direction: column; min-width: 0; line-height: 1.35; }
  .name { font-weight: 600; }
  .icon-button { display: grid; place-items: center; width: 32px; height: 32px; color: var(--text-3); }
  .icon-button:hover:not(:disabled) { color: var(--text); }
  .icon-button:disabled { cursor: not-allowed; }
</style>

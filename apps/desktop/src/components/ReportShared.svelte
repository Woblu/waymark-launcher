<script lang="ts">
  import { api } from '../lib/api';
  import type { JoinedShare } from '../lib/api';
  import { app } from '../lib/state.svelte';
  import Modal from './Modal.svelte';

  let { shared, onclose }: { shared: JoinedShare; onclose: () => void } = $props();

  const REASONS = [
    { id: 'malware', label: 'It has malware in it' },
    { id: 'content', label: 'Something in it is offensive or illegal' },
    { id: 'stolen', label: 'It passes on work without permission' },
    { id: 'other', label: 'Something else' },
  ];

  let reason = $state(REASONS[0].id);
  let details = $state('');
  let block = $state(false);
  let busy = $state(false);

  async function send(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    try {
      await api.shareReport(shared.id, `${reason}: ${details.trim()}`);
      if (block) await api.friendBlock(shared.ownerId);
      await app.loadFriends();
      app.toast('good', 'Report sent');
      onclose();
    } catch (error) {
      app.fail(error, 'Could not send the report');
    }
    busy = false;
  }
</script>

<Modal title="Report {shared.name}" width={460} {onclose}>
  <form onsubmit={send}>
    <p class="muted">This goes to the people who make Waymark Launcher, with your username.</p>
    <div class="form-row">
      <label for="report-reason">What's wrong</label>
      <select id="report-reason" class="field" bind:value={reason}>
        {#each REASONS as item (item.id)}<option value={item.id}>{item.label}</option>{/each}
      </select>
    </div>
    <div class="form-row">
      <label for="report-details">Details</label>
      <textarea id="report-details" class="field" rows="4" maxlength="900" bind:value={details}></textarea>
    </div>
    <label class="check"><input type="checkbox" bind:checked={block} /> {`Block ${shared.owner} too`}</label>
    <div class="buttons">
      <button type="button" class="btn" onclick={onclose}>Cancel</button>
      <button class="btn primary" disabled={busy || (reason === 'other' && !details.trim())}>Send report</button>
    </div>
  </form>
</Modal>

<style>
  textarea { height: auto; padding: 6px 9px; resize: vertical; }
  .check { display: flex; align-items: center; gap: 8px; cursor: pointer; }
  .buttons { display: flex; justify-content: flex-end; gap: 8px; margin-top: 16px; }
</style>

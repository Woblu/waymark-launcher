<script lang="ts">
  // An instance someone shares with the player, before any of it is installed.
  import { untrack } from 'svelte';
  import { api } from '../lib/api';
  import type { SharedPreview } from '../lib/api';
  import { loaderName } from '../lib/format';
  import { app } from '../lib/state.svelte';
  import Modal from './Modal.svelte';
  import ReportShared from './ReportShared.svelte';
  import SharedChanges from './SharedChanges.svelte';

  let { offer }: { offer: string } = $props();

  // Closing clears the offer, and the install goes on after that.
  const id = untrack(() => offer);

  let preview = $state<SharedPreview | null>(null);
  let canSandbox = $state(false);
  let reporting = $state(false);
  const invitation = $derived(app.shared?.joined.find((one) => one.id === id));

  const close = () => (app.sharedOffer = null);

  $effect(() => {
    api.sharedPreview(id).then((found) => (preview = found), (error) => {
      app.fail(error, 'Could not open that shared instance');
      close();
    });
    api.sandboxProblem().then((problem) => (canSandbox = !problem), () => {});
  });

  async function install(sandboxed = false) {
    close();
    try {
      const { instance, manual } = await api.installShared(id);
      if (sandboxed) {
        const { sandbox } = await api.settings();
        await api.updateInstance(instance.id, { options: { env: [], fullscreen: false, sandbox: { ...sandbox, mode: 'always' } } });
      }
      await Promise.all([app.refresh(), app.loadShared()]);
      app.open(instance.id);
      if (!manual.length) app.toast('good', `${instance.name} is ready to play`);
    } catch (error) {
      app.fail(error, 'Could not install that shared instance');
    }
  }
</script>

{#if reporting && invitation}
  <ReportShared shared={invitation} onclose={close} />
{:else}
  <Modal title="Install a shared instance" width={540} onclose={close}>
    {#if !preview}
      <p class="muted">Looking at what's in it</p>
    {:else}
      <p class="name">{preview.name}</p>
      <p class="muted">{`${loaderName(preview.loader.kind)} ${preview.minecraft}`}</p>
      <p class="muted">{`Shared by ${preview.owner}`}</p>
      <SharedChanges changes={preview.changes} configs={preview.configs} plain />
      {#if preview.unknown.length}
        <div class="warning">
          <strong>{preview.unknown.length === 1 ? "1 file in it isn't on a store" : `${preview.unknown.length} files in it aren't on a store`}</strong>
          <p>No store has scanned it, and a mod can do anything on your computer that you can. Only install it if you trust whoever shared it.</p>
        </div>
      {/if}
      <p class="muted">You're asked before each update, and you can add mods of your own.</p>
    {/if}
    <div class="buttons">
      {#if invitation}<button class="btn quiet" onclick={() => (reporting = true)}>Report</button>{/if}
      <span class="spacer"></span>
      <button class="btn" onclick={close}>Cancel</button>
      {#if preview?.unknown.length && canSandbox}<button class="btn" onclick={() => install(true)}>Install in the sandbox</button>{/if}
      <button class="btn primary" disabled={!preview} onclick={() => install()}>{preview?.unknown.length ? 'Install anyway' : 'Install'}</button>
    </div>
  </Modal>
{/if}

<style>
  .name { font-size: var(--text-l); font-weight: 650; }
  .warning { margin-bottom: 12px; padding: 10px 12px; box-shadow: inset 3px 0 var(--warn); background: var(--raised); }
  .buttons { display: flex; gap: 8px; margin-top: 16px; }
  .spacer { flex: 1; }
</style>

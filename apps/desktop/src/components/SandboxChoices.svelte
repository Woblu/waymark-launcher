<script lang="ts">
  import { onMount } from 'svelte';
  import { X } from '@lucide/svelte';
  import { api, pickFolder } from '../lib/api';
  import type { SandboxSettings } from '../lib/api';
  import { asSentence } from '../lib/errors';

  // When the game is shut in and what it can reach then, for every instance or one.
  let { value = $bindable(), onchange }: { value: SandboxSettings; onchange?: () => void } = $props();

  const onWindows = navigator.userAgent.includes('Windows');

  /** Why this computer can't do it. */
  let problem = $state<string | null>(null);
  onMount(async () => {
    problem = await api.sandboxProblem().catch(() => null);
  });

  async function addFolder() {
    const folder = await pickFolder();
    if (!folder || value.folders.includes(folder)) return;
    value.folders = [...value.folders, folder];
    onchange?.();
  }

  function removeFolder(folder: string) {
    value.folders = value.folders.filter((other) => other !== folder);
    onchange?.();
  }
</script>

<div class="form-row">
  <label for="sandbox-mode">Play in a sandbox</label>
  <div>
    <select id="sandbox-mode" class="field when" bind:value={value.mode} onchange={() => onchange?.()}>
      <option value="never">Never</option>
      <option value="unknown">With files from outside Modrinth and CurseForge</option>
      <option value="always">Always</option>
    </select>
    <p class="form-hint">Mods can only open the instance's own folder and what you allow here. They can't open your other files or take your Minecraft sign-in.</p>
    {#if value.mode !== 'never'}
      {#if problem}
        <p class="form-hint problem">{asSentence(problem)}</p>
      {:else if onWindows}
        <p class="form-hint">Windows asks for permission the first time you play.</p>
      {/if}
      <p class="form-hint">Checking that the game still starts and finding the mod behind a crash don't work in the sandbox. Neither do wrapper commands or versions before 1.6.</p>
    {/if}
  </div>
</div>
{#if value.mode !== 'never'}
  <div class="form-row">
    <span class="form-label">The game can use</span>
    <div>
      <label class="check"><input type="checkbox" bind:checked={value.network} onchange={() => onchange?.()} /> The internet</label>
      <p class="form-hint">Servers and online skins need this.</p>
      <label class="check"><input type="checkbox" bind:checked={value.downloads} onchange={() => onchange?.()} /> Your Downloads folder, without changing it</label>
      <label class="check"><input type="checkbox" bind:checked={value.documents} onchange={() => onchange?.()} /> Your Documents folder, without changing it</label>
    </div>
  </div>
  <div class="form-row">
    <span class="form-label">Other folders</span>
    <div>
      {#each value.folders as folder (folder)}
        <div class="folder">
          <span class="path mono selectable" title={folder}>{folder}</span>
          <button type="button" class="btn quiet icon" aria-label="Remove" title="Remove" onclick={() => removeFolder(folder)}><X size={15} aria-hidden="true" /></button>
        </div>
      {/each}
      <button type="button" class="btn" onclick={addFolder}>Add a folder</button>
      <p class="form-hint">The game can read and change everything in these.</p>
    </div>
  </div>
{/if}

<style>
  .when { max-width: 400px; }
  .check { display: flex; align-items: center; gap: 8px; min-height: 36px; }
  .problem { color: var(--warn); }
  .folder { display: flex; align-items: center; gap: 8px; margin-bottom: 8px; }
  .path { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>

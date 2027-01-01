<script lang="ts">
  import { Check, CircleX, Pause, Play, X } from '@lucide/svelte';
  import { api } from '../lib/api';
  import { bytes, timeAgo, timeLeft } from '../lib/format';
  import { app } from '../lib/state.svelte';
  import type { TaskState } from '../lib/state.svelte';

  let { onclose }: { onclose: () => void } = $props();

  let element = $state<HTMLElement>();
  /** What opened it, to go back to. */
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;

  $effect(() => element?.focus());

  const percent = (task: TaskState) => (task.total > 1 ? Math.min(100, (task.done / task.total) * 100) : null);

  async function pause(task: TaskState) {
    // Shown at once. The list is right again with the next progress if this fails.
    if (await api.pauseTask(task.id, !task.paused).catch(() => false)) app.taskPaused(task.id, !task.paused);
  }

  function close() {
    onclose();
    opener?.focus();
  }

  function leave(event: PointerEvent) {
    const target = event.target as Element;
    if (!element?.contains(target) && !target.closest('[data-downloads]')) onclose();
  }
</script>

<svelte:window onpointerdown={leave} onkeydown={(event) => event.key === 'Escape' && close()} />

<div class="panel" role="dialog" aria-label="Downloads" tabindex="-1" bind:this={element}>
  <header>
    <h2>Downloads</h2>
    <button class="btn icon quiet" aria-label="Close" title="Close" onclick={close}><X size={16} /></button>
  </header>
  <div class="list">
    {#each app.tasks as task (task.id)}
      {@const share = percent(task)}
      <div class="job">
        <div class="line">
          <strong class="truncate">{task.title}</strong>
          {#if task.downloading}
            <button class="act" aria-label={task.paused ? 'Resume' : 'Pause'} title={task.paused ? 'Resume' : 'Pause'} onclick={() => pause(task)}>
              {#if task.paused}<Play size={15} />{:else}<Pause size={15} />{/if}
            </button>
            <button class="act stop" aria-label="Cancel" title="Cancel" onclick={() => api.cancelTask(task.id)}><X size={16} /></button>
          {/if}
        </div>
        <span class="bar" class:unknown={share === null} class:paused={task.paused}><span style:width="{share ?? 100}%"></span></span>
        <div class="facts tabular">
          <span>{task.paused ? 'Paused' : task.detail}</span>
          {#if task.downloading && task.total > 1}<span>{`${bytes(task.done)} of ${bytes(task.total)}`}</span>{/if}
          {#if task.rate}
            <span>{`${bytes(task.rate)}/s`}</span>
            <span>{timeLeft((task.total - task.done) / task.rate)}</span>
          {/if}
        </div>
      </div>
    {:else}
      {#if !app.finishedTasks.length}<p class="faint">Nothing is downloading.</p>{/if}
    {/each}
    {#if app.finishedTasks.length}
      <div class="line past">
        <h3>Finished</h3>
        <button class="textlink small" onclick={() => (app.finishedTasks = [])}>Clear</button>
      </div>
      {#each app.finishedTasks as task (task.id)}
        <div class="done">
          <span class="mark {task.result}">{#if task.result === 'done'}<Check size={15} />{:else if task.result === 'failed'}<CircleX size={15} />{:else}<X size={15} />{/if}</span>
          <span class="truncate" title={task.message}>{task.title}</span>
          <span class="faint small">{task.result === 'done' ? timeAgo(task.at) : task.result === 'failed' ? 'Failed' : 'Cancelled'}</span>
        </div>
      {/each}
    {/if}
  </div>
</div>

<style>
  .panel {
    position: fixed;
    right: var(--gutter);
    bottom: calc(var(--playbar) + 8px);
    z-index: 40;
    display: flex;
    flex-direction: column;
    width: min(420px, calc(100vw - 2 * var(--gutter)));
    max-height: min(480px, calc(100vh - 200px));
    padding: 14px 16px 16px;
    background: var(--raised);
    border: 1px solid var(--line);
    box-shadow: 0 18px 50px rgb(0 0 0 / 0.45);
    outline: none;
  }
  header, .line { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  h2 { margin: 0; font-size: var(--text-m); }
  h3 { margin: 0; color: var(--text-2); font-size: var(--text-s); font-weight: 600; }
  .list { display: flex; flex-direction: column; gap: 14px; margin-top: 10px; overflow-y: auto; }
  .list p { margin: 0; }
  .job { display: flex; flex-direction: column; gap: 6px; }
  .line strong { flex: 1; min-width: 0; font-weight: 600; }
  .line { min-height: 28px; }
  .act { flex: none; display: grid; place-items: center; width: 28px; height: 28px; color: var(--text-2); }
  .act:hover { color: var(--text); }
  .act.stop:hover { color: var(--bad); }
  .bar { display: block; overflow: hidden; width: 100%; height: 5px; background: var(--control); }
  .bar span { display: block; height: 100%; background: var(--accent); }
  .bar.unknown span { opacity: 0.45; }
  .bar.paused span { background: var(--text-3); }
  .facts { display: flex; flex-wrap: wrap; gap: 2px 14px; color: var(--text-2); font-size: var(--text-xs); }
  .past { margin-top: 2px; }
  .done { display: flex; align-items: center; gap: 9px; min-width: 0; color: var(--text-2); }
  .done .truncate { flex: 1; min-width: 0; }
  .done > :last-child { flex: none; }
  .mark { flex: none; display: grid; }
  .mark.done { color: var(--good); }
  .mark.failed { color: var(--bad); }
  .mark.cancelled { color: var(--text-3); }
</style>

<script lang="ts">
  // Sharing an instance with friends: who has it, and sending them new versions.
  // For someone it's shared with, where it came from and the way out.
  import { UserPlus } from '@lucide/svelte';
  import Modal from '../components/Modal.svelte';
  import ReportShared from '../components/ReportShared.svelte';
  import SendShared from '../components/SendShared.svelte';
  import { api } from '../lib/api';
  import type { InviteCode, LibraryEntry, SharedMember } from '../lib/api';
  import { day, timeAgo } from '../lib/format';
  import { app } from '../lib/state.svelte';

  const CODE_DAYS = 7;
  const CODE_USES = 10;

  let { entry }: { entry: LibraryEntry } = $props();

  let sending = $state(false);
  let reporting = $state(false);
  let code = $state<InviteCode | null>(null);
  let asking = $state<{ what: 'stop' } | { what: 'leave' } | { what: 'remove'; member: SharedMember } | null>(null);

  const link = $derived(entry.sharing);
  const owned = $derived(link?.role === 'owner' ? app.shared?.owned.find((one) => one.id === link.id) : undefined);
  const joined = $derived(link?.role === 'member' ? app.shared?.joined.find((one) => one.id === link.id) : undefined);
  const invitable = $derived((app.friends?.friends ?? []).filter((friend) => !owned?.members.some((member) => member.id === friend.id)));

  $effect(() => void app.loadShared());

  /** Runs a change on the server, then shows how things stand now. */
  async function change(work: () => Promise<unknown>, failure: string) {
    try {
      await work();
      await Promise.all([app.refresh(), app.loadShared()]);
    } catch (error) {
      app.fail(error, failure);
    }
  }

  function invite(event: MouseEvent) {
    if (!owned) return;
    const box = (event.currentTarget as HTMLElement).getBoundingClientRect();
    const { id } = owned;
    app.menu = {
      x: box.left,
      y: box.bottom + 4,
      items: invitable.map((friend) => ({ label: friend.username, run: () => change(() => api.shareInvite(id, friend.id), 'Could not invite them') })),
    };
  }

  const makeCode = () => change(async () => (code = await api.shareMakeCode(owned!.id, CODE_DAYS, CODE_USES)), 'Could not make a code');

  async function copyCode() {
    if (!code) return;
    await navigator.clipboard.writeText(code.code);
    app.toast('good', 'Code copied');
  }

  async function confirmed() {
    const was = asking;
    asking = null;
    if (!was || !link) return;
    if (was.what === 'stop') await change(() => api.stopSharing(link.id), 'Could not stop sharing');
    else if (was.what === 'leave') await change(() => api.leaveShared(link.id), 'Could not leave');
    else {
      // Its code stops working with them, or they could walk straight back in.
      code = null;
      await change(() => api.shareRemove(link.id, was.member.id), 'Could not remove them');
    }
    app.contentTick++;
  }
</script>

<div class="page">
  {#if !app.friendsAvailable}
    <h2>Friends aren't available yet</h2>
    <p class="muted">This copy of Waymark Launcher isn't connected to the friends server.</p>
  {:else if !app.friendAccount}
    <h2>Sign in to share</h2>
    <p class="muted">Sharing uses your Waymark Launcher account, the same one your friends list is on.</p>
    <div class="row"><button class="btn primary" onclick={() => app.go('friends')}>Go to Friends</button></div>
  {:else if !app.shared}
    <h2>Sharing isn't available right now</h2>
    <p class="muted">The friends server didn't answer. Nothing in this instance has changed.</p>
    <div class="row"><button class="btn" onclick={() => app.loadShared()}>Try again</button></div>
  {:else if !link}
    <h2>Share this instance with friends</h2>
    <p class="muted">They get the same mods and settings as you. When you change something, send an update, and they're asked to install it before they play.</p>
    <p class="muted">Mods on Modrinth and CurseForge are downloaded from there. Other mods and your settings files are uploaded to the friends server, where only the players you let in can get them.</p>
    <div class="row">
      <button class="btn primary" onclick={() => (sending = true)}>Share this instance</button>
      <button class="btn" onclick={() => (app.instanceDialog = { kind: 'share', id: entry.id })}>Send it just once</button>
    </div>
  {:else if link.role === 'owner' && link.account !== app.friendAccount}
    <h2>Shared from another account</h2>
    <p class="muted">{`${link.account} shares this instance. Sign in as them to send updates.`}</p>
    <div class="row"><button class="btn" onclick={() => app.go('friends')}>Go to Friends</button></div>
  {:else if link.role === 'owner' && !owned}
    <h2>This isn't shared any more</h2>
    <p class="muted">Sharing was stopped from somewhere else. The instance itself is as it was.</p>
    <div class="row"><button class="btn" onclick={() => change(() => api.stopSharing(link.id), 'Could not stop sharing')}>OK</button></div>
  {:else if owned}
    <div class="head">
      <div>
        <h2>{`Version ${owned.revision}`}</h2>
        <p class="muted">{`Sent ${timeAgo(owned.updatedAt)}`}</p>
      </div>
      <button class="btn primary" onclick={() => (sending = true)}>Send an update</button>
    </div>

    <section>
      <div class="head">
        <h3>Players</h3>
        {#if invitable.length}<button class="btn" onclick={invite}><UserPlus size={16} /> Invite a friend</button>{/if}
      </div>
      {#if owned.members.length}
        <ul>
          {#each owned.members as member (member.id)}
            <li>
              <span class="name">{member.username}</span>
              <span class="faint">{member.joined ? 'Joined' : 'Invited'}</span>
              <button class="btn" onclick={() => (asking = { what: 'remove', member })}>Remove</button>
            </li>
          {/each}
        </ul>
      {:else}
        <p class="muted">Nobody else has this yet.</p>
      {/if}
    </section>

    <section>
      <h3>Invite with a code</h3>
      <p class="muted">For someone who isn't on your friends list. They need a Waymark Launcher account, and paste it under Import when adding an instance.</p>
      {#if code}
        <div class="row">
          <input class="field mono" readonly aria-label="Invite code" value={code.code} />
          <button class="btn" onclick={copyCode}>Copy code</button>
        </div>
        <p class="form-hint">{`Works for 10 players until ${day(code.expiresAt)}. Making a new one ends it.`}</p>
      {/if}
      <div class="row"><button class="btn" onclick={makeCode}>{code ? 'Make a new code' : 'Make a code'}</button></div>
    </section>

    <section><button class="btn danger" onclick={() => (asking = { what: 'stop' })}>Stop sharing</button></section>
  {:else if joined}
    <h2>{`Shared by ${joined.owner}`}</h2>
    <p class="muted">When they send an update, you're asked to install it before you play. Mods you add and files you edit stay yours.</p>
    <p class="muted">{`Version ${joined.revision}, sent ${timeAgo(joined.updatedAt)}`}</p>
    <div class="row">
      <button class="btn" onclick={() => (asking = { what: 'leave' })}>Leave</button>
      <button class="btn quiet" onclick={() => (reporting = true)}>Report</button>
    </div>
  {:else}
    <h2>This isn't shared with you any more</h2>
    <p class="muted">You won't get updates, but your copy still works. Keep it as an instance of your own.</p>
    <div class="row"><button class="btn" onclick={() => change(() => api.leaveShared(link.id), 'Could not leave')}>Keep it as mine</button></div>
  {/if}
</div>

{#if sending}<SendShared {entry} onclose={() => (sending = false)} />{/if}
{#if reporting && joined}<ReportShared shared={joined} onclose={() => (reporting = false)} />{/if}
{#if asking}
  {@const title = asking.what === 'stop' ? 'Stop sharing' : asking.what === 'leave' ? 'Leave this shared instance' : 'Remove this player'}
  <Modal {title} width={430} onclose={() => (asking = null)}>
    <p class="muted">
      {#if asking.what === 'stop'}Nobody gets updates any more, and the uploaded files are deleted. Players keep the copy they have, and so do you.
      {:else if asking.what === 'leave'}You won't get updates any more. The instance stays in your library, with everything in it.
      {:else}{`${asking.member.username} won't get updates any more, and the invite code stops working. They keep the copy they have.`}{/if}
    </p>
    <div class="buttons">
      <button class="btn" onclick={() => (asking = null)}>Cancel</button>
      <button class="btn primary" onclick={confirmed}>{asking.what === 'stop' ? 'Stop sharing' : asking.what === 'leave' ? 'Leave' : 'Remove'}</button>
    </div>
  </Modal>
{/if}

<style>
  .page { height: 100%; overflow-y: auto; padding: 16px var(--gutter) var(--gutter); }
  .page > * { max-width: 640px; }
  h2 { margin-bottom: 4px; font-size: var(--text-l); }
  h3 { font-size: var(--text-m); font-weight: 600; }
  p + p { margin-top: 8px; }
  section { margin-top: 20px; padding-top: 16px; border-top: 1px solid var(--line); }
  .head { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  .row { display: flex; gap: 8px; margin-top: 12px; }
  .row .field { max-width: 220px; }
  li { display: flex; align-items: center; gap: 12px; min-height: 52px; box-shadow: inset 0 -1px var(--line); }
  .name { flex: 1; min-width: 0; font-weight: 650; }
  .buttons { display: flex; justify-content: flex-end; gap: 8px; padding-top: 16px; }
</style>

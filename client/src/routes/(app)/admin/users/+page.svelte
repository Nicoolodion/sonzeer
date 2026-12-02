<script lang="ts">
  import { useQueryClient } from '@tanstack/svelte-query';
  import { onMount } from 'svelte';
  import { toast } from 'svelte-sonner';

  import { admin } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { profile } from '$lib/stores/profile.svelte';
  import { relativeTime } from '$lib/audio/format';
  import Button from '$lib/components/primitives/Button.svelte';

  interface AdminUser {
    id: string;
    username: string;
    display_name: string;
    email?: string | null;
    role: string;
    is_active: boolean;
    created_at: string;
    last_login_at?: string | null;
    deleted_at?: string | null;
  }

  const profileId = $derived(profile.profile?.id ?? '');
  const queryClient = useQueryClient();
  let q = $state('');
  let users = $state<AdminUser[]>([]);
  let loading = $state(true);
  let dialog = $state<HTMLDialogElement | null>(null);
  let username = $state('');
  let password = $state('');
  let role = $state('user');

  onMount(() => {
    void load();
  });

  async function load() {
    loading = true;
    try {
      const response = await admin.users({ q: q || undefined, limit: 100 });
      users = (response.items ?? []) as unknown as AdminUser[];
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      loading = false;
    }
  }

  async function create(event: SubmitEvent) {
    event.preventDefault();
    try {
      await admin.createUser({ username, password, role });
      dialog?.close();
      username = '';
      password = '';
      await load();
      toast.success('User created');
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function patch(user: AdminUser, body: Record<string, unknown>) {
    try {
      await admin.updateUser(user.id, body);
      await load();
      toast.success('Saved');
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function reset(user: AdminUser) {
    try {
      const result = await admin.resetPassword(user.id);
      const password = result.temporary_password ?? result.password ?? '';
      await navigator.clipboard.writeText(password).catch(() => {});
      toast.success(`Temporary password: ${password} (copied)`);
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function remove(user: AdminUser, purge: boolean) {
    const label = purge ? 'permanently delete' : 'disable';
    if (!confirm(`${label} ${user.username}?`)) return;
    try {
      await admin.deleteUser(user.id, purge);
      await load();
      void queryClient.invalidateQueries({ queryKey: ['admin-stats', profileId] });
      toast.success('Done');
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }
</script>

<div class="page">
  <header>
    <h1 class="editorial">Users</h1>
    <div class="row">
      <input
        bind:value={q}
        placeholder="Search users"
        onkeydown={(event) => {
          if (event.key === 'Enter') void load();
        }}
      />
      <Button variant="ghost" onclick={load}>Search</Button>
      <Button onclick={() => dialog?.showModal()}>New user</Button>
    </div>
  </header>

  {#if loading}
    <p class="hint">Loading…</p>
  {:else if users.length === 0}
    <p class="hint">No users.</p>
  {:else}
    <div class="table">
      <div class="thead">
        <span>User</span><span>Role</span><span>Status</span><span>Last login</span><span></span>
      </div>
      {#each users as user (user.id)}
        <div class="tr" class:deleted={user.deleted_at}>
          <div>
            <p class="title">{user.display_name || user.username}</p>
            <p class="sub">@{user.username} {user.email ? `· ${user.email}` : ''}</p>
          </div>
          <div>
            <span class="role" class:admin={user.role === 'admin'}>{user.role}</span>
          </div>
          <div>
            <button
              class="toggle"
              class:on={user.is_active}
              onclick={() => patch(user, { is_active: !user.is_active })}
            >
              {user.deleted_at ? 'deleted' : user.is_active ? 'active' : 'disabled'}
            </button>
          </div>
          <span class="hint">{relativeTime(user.last_login_at) || 'never'}</span>
          <div class="actions">
            <button class="small" onclick={() => reset(user)}>Reset</button>
            {#if !user.deleted_at}
              <button class="small danger" onclick={() => remove(user, false)}>Disable</button>
            {:else}
              <button class="small danger" onclick={() => remove(user, true)}>Purge</button>
            {/if}
          </div>
        </div>
      {/each}
    </div>
  {/if}
</div>

<dialog bind:this={dialog} class="dialog panel">
  <form onsubmit={create} class="form">
    <h3>New user</h3>
    <input bind:value={username} placeholder="Username" required />
    <input bind:value={password} type="password" placeholder="Password" required />
    <select bind:value={role}>
      <option value="user">user</option>
      <option value="admin">admin</option>
    </select>
    <div class="row end">
      <Button variant="ghost" onclick={() => dialog?.close()}>Cancel</Button>
      <Button type="submit">Create</Button>
    </div>
  </form>
</dialog>

<style>
  .page {
    display: grid;
    gap: 14px;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
  }
  h1 {
    margin: 0;
    font-size: 30px;
  }
  .row {
    display: flex;
    gap: 8px;
  }
  .row.end {
    justify-content: flex-end;
  }
  input,
  select {
    padding: 8px 10px;
    border-radius: 8px;
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text);
    font: inherit;
    font-size: 12.5px;
  }
  .table {
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    overflow: hidden;
  }
  .thead,
  .tr {
    display: grid;
    grid-template-columns: minmax(0, 1.6fr) 110px 110px 120px 150px;
    gap: 10px;
    align-items: center;
    padding: 10px 12px;
  }
  .thead {
    background: var(--surface-2);
    font-size: 10.5px;
    text-transform: uppercase;
    letter-spacing: 0.12em;
    color: var(--text-faint);
  }
  .tr {
    border-top: 1px solid var(--border);
    font-size: 12.5px;
  }
  .tr.deleted {
    opacity: 0.6;
  }
  .title {
    margin: 0;
  }
  .sub {
    margin: 2px 0 0;
    color: var(--text-faint);
    font-size: 11.5px;
  }
  .role {
    display: inline-block;
    padding: 3px 10px;
    border-radius: 999px;
    border: 1px solid var(--border);
    color: var(--text-muted);
    font-size: 11px;
  }
  .role.admin {
    color: var(--accent);
    border-color: color-mix(in oklab, var(--accent) 40%, transparent);
    background: var(--accent-soft);
  }
  .toggle {
    border: 1px solid var(--border);
    background: none;
    color: var(--text-muted);
    border-radius: 999px;
    padding: 3px 9px;
    font-size: 11px;
    cursor: pointer;
  }
  .toggle.on {
    color: var(--success);
    border-color: color-mix(in oklab, var(--success) 40%, transparent);
  }
  .actions {
    display: flex;
    gap: 4px;
    justify-content: flex-end;
  }
  .small {
    background: none;
    border: 1px solid var(--border);
    color: var(--text-muted);
    border-radius: 6px;
    padding: 3px 8px;
    font-size: 11px;
    cursor: pointer;
  }
  .small.danger {
    color: var(--danger);
  }
  .hint {
    color: var(--text-faint);
    font-size: 12px;
  }
  .dialog {
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    padding: 20px;
    width: min(380px, 92vw);
    color: var(--text);
    box-shadow: var(--shadow-2);
  }
  .dialog::backdrop {
    background: rgb(0 0 0 / 0.55);
  }
  .form {
    display: grid;
    gap: 10px;
  }
  h3 {
    margin: 0;
    font-family: var(--font-serif);
    font-size: 20px;
  }
</style>

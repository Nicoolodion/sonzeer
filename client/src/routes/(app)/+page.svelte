<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { Search } from 'lucide-svelte';

  import { queries } from '$lib/api/queries';
  import { relativeTime } from '$lib/audio/format';
  import { t } from '$lib/i18n/en';
  import { profile } from '$lib/stores/profile.svelte';
  import { player } from '$lib/stores/player.svelte';
  import PlaylistCard from '$lib/components/music/PlaylistCard.svelte';
  import TrackList from '$lib/components/music/TrackList.svelte';
  import SectionHeader from '$lib/components/primitives/SectionHeader.svelte';
  import Skeleton from '$lib/components/primitives/Skeleton.svelte';
  import Cover from '$lib/components/music/Cover.svelte';

  const profileId = $derived(profile.profile?.id ?? '');
  const enabled = $derived(!!profile.profile?.id);

  const recentAdded = createQuery(() => ({
    ...queries.library(profileId, { limit: 10, sort: 'added_at' }),
    enabled
  }));
  const favorites = createQuery(() => ({ ...queries.favorites(profileId), enabled }));
  const history = createQuery(() => ({ ...queries.history(profileId), enabled }));
  const playlists = createQuery(() => ({ ...queries.playlists(profileId), enabled }));

  const hour = new Date().getHours();
  const greeting = hour < 12 ? 'Good morning' : hour < 18 ? 'Good afternoon' : 'Good evening';
  const recentTracks = $derived(recentAdded.data?.items ?? []);
  const favoriteTracks = $derived(favorites.data?.items ?? []);
  const historyItems = $derived(history.data?.items ?? []);
</script>

<div class="home">
  <section class="hero">
    <div class="hero-copy">
      <p class="eyebrow">{greeting}, {profile.user?.display_name || profile.user?.username}</p>
      <h1 class="editorial">{t('home.hero')}</h1>
      <p class="lede">
        {profile.profile?.server_name} · {profile.profile?.server_version
          ? `v${profile.profile.server_version}`
          : 'connected'}
      </p>
      <a class="search-cta" href="/search">
        <Search size={15} />
        <span>{t('search.placeholder')}</span>
      </a>
    </div>
    <div class="hero-art" aria-hidden="true">
      {#if player.item}
        <Cover kind="track" id={player.item.track_id} size={512} alt="" radius="var(--radius-xl)" />
      {:else if recentTracks[0]}
        <Cover kind="track" id={recentTracks[0].id} size={512} alt="" radius="var(--radius-xl)" />
      {/if}
    </div>
  </section>

  {#if player.item}
    <SectionHeader title={t('home.continue')} label="Pick up where you left off" />
    <div class="continue">
      <div class="continue-art">
        <Cover kind="track" id={player.item.track_id} size={512} alt={player.item.title} />
      </div>
      <div class="continue-meta">
        <p class="title">{player.item.title}</p>
        <p class="sub">{player.item.artist} {player.item.album ? `· ${player.item.album}` : ''}</p>
        <p class="hint">{Math.round(player.progress * 100)}% played</p>
      </div>
    </div>
  {/if}

  <SectionHeader title={t('home.added')} label="Fresh in your library">
    <a class="link" href="/library">All songs</a>
  </SectionHeader>
  {#if recentAdded.isLoading}
    <div class="loading">
      <Skeleton height="44px" /><Skeleton height="44px" /><Skeleton height="44px" />
    </div>
  {:else}
    <TrackList
      tracks={recentTracks}
      emptyTitle="Your library is empty"
      emptyDetail="Search for a song and save it to start building your library."
    />
  {/if}

  <SectionHeader title={t('home.playlists')} label="Collections">
    <a class="link" href="/playlists">All playlists</a>
  </SectionHeader>
  <div class="grid">
    {#each playlists.data?.items ?? [] as playlist (playlist.id)}
      <PlaylistCard {playlist} />
    {:else}
      <p class="empty">No playlists yet. Create one from the sidebar.</p>
    {/each}
  </div>

  <SectionHeader title={t('home.favorites')} label="Loved">
    <a class="link" href="/favorites">All favorites</a>
  </SectionHeader>
  {#if favoriteTracks.length === 0}
    <p class="empty">Tracks you love will show up here.</p>
  {:else}
    <TrackList tracks={favoriteTracks.slice(0, 6)} showAlbum={true} />
  {/if}

  <SectionHeader title={t('home.recent')} label="History" />
  {#if historyItems.length === 0}
    <p class="empty">Nothing played yet.</p>
  {:else}
    <ul class="history">
      {#each historyItems.slice(0, 8) as entry (entry.id)}
        <li>
          <span class="h-title">{entry.title}</span>
          <span class="h-artist">{entry.artist ?? ''}</span>
          <span class="h-time">{relativeTime(entry.played_at)}</span>
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .home {
    max-width: 1180px;
    margin: 0 auto;
    padding-top: 10px;
  }
  .hero {
    display: grid;
    grid-template-columns: minmax(0, 1.4fr) minmax(180px, 0.6fr);
    gap: 28px;
    align-items: center;
    padding: 28px 0 8px;
  }
  .eyebrow {
    margin: 0 0 8px;
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.18em;
    color: var(--accent);
  }
  h1 {
    margin: 0;
    font-size: clamp(38px, 6vw, 66px);
    line-height: 0.98;
    letter-spacing: -0.02em;
  }
  .lede {
    margin: 10px 0 18px;
    color: var(--text-muted);
    font-size: 13px;
  }
  .search-cta {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 11px 16px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-muted);
    max-width: 430px;
    font-size: 13px;
  }
  .search-cta:hover {
    border-color: var(--border-strong);
    color: var(--text);
  }
  .hero-art {
    width: min(260px, 30vw);
    margin-left: auto;
    filter: drop-shadow(0 30px 60px rgb(0 0 0 / 0.35));
  }
  .continue {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--surface-1);
    max-width: 560px;
  }
  .continue-art {
    width: 64px;
    flex: 0 0 auto;
  }
  .continue-meta .title {
    margin: 0;
    font-size: 15px;
  }
  .continue-meta .sub {
    margin: 2px 0 0;
    color: var(--text-muted);
    font-size: 12px;
  }
  .continue-meta .hint {
    margin: 6px 0 0;
    color: var(--text-faint);
    font-size: 11px;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
    gap: 18px;
  }
  .loading {
    display: grid;
    gap: 8px;
  }
  .link {
    font-size: 12px;
    color: var(--text-muted);
  }
  .link:hover {
    color: var(--accent);
  }
  .empty {
    margin: 0;
    color: var(--text-faint);
    font-size: 13px;
  }
  .history {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 1px;
  }
  .history li {
    display: grid;
    grid-template-columns: minmax(0, 1.4fr) minmax(0, 1fr) auto;
    gap: 12px;
    padding: 8px 10px;
    border-radius: 8px;
    font-size: 12.5px;
  }
  .history li:hover {
    background: var(--surface-2);
  }
  .h-artist {
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .h-time {
    color: var(--text-faint);
  }
  @media (max-width: 800px) {
    .hero {
      grid-template-columns: 1fr;
    }
    .hero-art {
      display: none;
    }
    .history li {
      grid-template-columns: 1fr auto;
    }
    .h-artist {
      display: none;
    }
  }
</style>

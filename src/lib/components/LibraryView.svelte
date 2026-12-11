<script lang="ts">
  import { onMount } from "svelte";
  import { fade, fly } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import { autofocus, clickOutside, lazyCover } from "#lib/actions.ts";
  import GlassScrollbar from "./GlassScrollbar.svelte";
  import {
    coverKey,
    fmt,
    type DownloadProgress,
    type Item,
    type Meta,
    type Playlist,
    type ScanProgress,
    type SortKey,
  } from "#lib/types.ts";

  const ROW_STRIDE = 58; // 56px row + 2px gap
  const OVERSCAN = 10;

  let {
    library,
    filteredLibrary,
    selection,
    cursor,
    currentId,
    playing,
    search = $bindable(),
    ytInput = $bindable(),
    ytFormat = $bindable(),
    embedLyricsPref = $bindable(),
    closeToTray = $bindable(),
    animatedEq = $bindable(),
    addMenuOpen = $bindable(),
    activeTab = $bindable(),
    browseGroup = $bindable(),
    favorites,
    playlists,
    watchedFolders,
    loading,
    scanProgress,
    downloading,
    downloadProgress,
    sortKey,
    sortDir,
    thumbs,
    homeListEl = $bindable(),
    filterEl = $bindable(),
    onensureThumb,
    onsortBy,
    onplaySelection,
    onaddToQueue,
    onopenEditor,
    onremoveSelected,
    ondeselect,
    onaddFiles,
    onaddFolder,
    onrescanFolders,
    onremoveWatchedFolder,
    onclearWatchedFolders,
    ondownloadFromYt,
    oncancelDownload,
    onclearLibrary,
    ontoggleFavorite,
    oncreatePlaylist,
    ondeletePlaylist,
    onlistKey,
    onrowClick,
    onplayFromLibrary,
    onopenContext,
    ontargetItems,
    ontargets,
    onremoveRow,
    onreorderPlaylist,
  }: {
    library: Item[];
    filteredLibrary: Item[];
    selection: Set<number>;
    cursor: number | null;
    currentId: number | null;
    playing: boolean;
    search: string;
    ytInput: string;
    ytFormat: "opus" | "mp3";
    embedLyricsPref: boolean;
    closeToTray: boolean;
    animatedEq: boolean;
    addMenuOpen: boolean;
    activeTab: string;
    browseGroup: string | null;
    favorites: Set<string>;
    playlists: Playlist[];
    watchedFolders: string[];
    loading: boolean;
    scanProgress: ScanProgress | null;
    downloading: boolean;
    downloadProgress: DownloadProgress | null;
    sortKey: SortKey;
    sortDir: "asc" | "desc";
    thumbs: Record<string, string | null>;
    homeListEl: HTMLUListElement | undefined;
    filterEl: HTMLInputElement | undefined;
    onensureThumb: (t: Meta) => void;
    onsortBy: (key: SortKey) => void;
    onplaySelection: () => void;
    onaddToQueue: (items: Item[]) => void;
    onopenEditor: (items: Item[]) => void;
    onremoveSelected: () => void;
    ondeselect: () => void;
    onaddFiles: () => void;
    onaddFolder: () => void;
    onrescanFolders: () => void;
    onremoveWatchedFolder: (folder: string) => void;
    onclearWatchedFolders: () => void;
    ondownloadFromYt: () => void;
    oncancelDownload: () => void;
    onclearLibrary: () => void;
    ontoggleFavorite: (items: Item[]) => void;
    oncreatePlaylist: (name: string) => boolean | void;
    ondeletePlaylist: (id: string) => void;
    onlistKey: (e: KeyboardEvent) => void;
    onrowClick: (e: MouseEvent, t: Item) => void;
    onplayFromLibrary: (uid: number) => void;
    onopenContext: (e: MouseEvent, t: Item, scope: "library" | "queue") => void;
    ontargetItems: (t: Item) => Item[];
    ontargets: (t: Item) => Set<number>;
    onremoveRow: (uids: Set<number>) => void;
    onreorderPlaylist: (uids: Set<number>, targetIdx: number) => void;
  } = $props();

  const hasThumb = (t: Meta) => coverKey(t) in thumbs;
  const folderLabel = (f: string) =>
    f.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || f;

  // Inline "New playlist" input
  let creatingPlaylist = $state(false);
  let newPlaylistName = $state("");
  const duplicatePlaylist = $derived.by(() => {
    const clean = newPlaylistName.trim().toLowerCase();
    if (!clean) return false;
    return playlists.some((p) => p.name.trim().toLowerCase() === clean);
  });

  function cancelPlaylist() {
    creatingPlaylist = false;
    newPlaylistName = "";
  }

  function submitPlaylist() {
    const name = newPlaylistName.trim();
    if (!name) return;
    if (oncreatePlaylist(name) === false) return;
    cancelPlaylist();
  }

  // Albums & Artists browse cards
  const showBrowseGrid = $derived(
    (activeTab === "albums" || activeTab === "artists") &&
      browseGroup === null &&
      !search.trim(),
  );

  type GroupCard = { name: string; sub: string; count: number; sample: Item };
  const groupCards = $derived.by<GroupCard[]>(() => {
    if (!showBrowseGrid) return [];
    const map = new Map<string, GroupCard>();
    for (const t of library) {
      const name = activeTab === "albums" ? t.album : t.artist;
      const existing = map.get(name);
      if (existing) {
        existing.count += 1;
      } else {
        map.set(name, {
          name,
          sub: activeTab === "albums" ? t.artist : "",
          count: 1,
          sample: t,
        });
      }
    }
    return [...map.values()].sort((a, b) =>
      a.name.localeCompare(b.name, undefined, {
        numeric: true,
        sensitivity: "base",
      }),
    );
  });

  // Virtual scrolling state for the song list
  let scrollTop = $state(0);
  let viewHeight = $state(600);

  const startIdx = $derived(
    Math.max(0, Math.floor(scrollTop / ROW_STRIDE) - OVERSCAN),
  );
  const endIdx = $derived(
    Math.min(
      filteredLibrary.length,
      Math.ceil((scrollTop + viewHeight) / ROW_STRIDE) + OVERSCAN,
    ),
  );
  const visibleSlice = $derived(filteredLibrary.slice(startIdx, endIdx));
  const topPad = $derived(startIdx * ROW_STRIDE);
  const bottomPad = $derived(
    Math.max(0, (filteredLibrary.length - endIdx) * ROW_STRIDE),
  );

  onMount(() => {
    if (!homeListEl) return;
    viewHeight = homeListEl.clientHeight || 600;
    const ro = new ResizeObserver((entries) => {
      const h = entries[0]?.contentRect.height;
      if (h && h > 0) viewHeight = h;
      if (homeListEl) scrollTop = homeListEl.scrollTop;
    });
    ro.observe(homeListEl);
    return () => ro.disconnect();
  });

  // Reset scroll to top when switching tabs or browse groups
  $effect(() => {
    void activeTab;
    void browseGroup;
    if (homeListEl) {
      homeListEl.scrollTop = 0;
      scrollTop = 0;
    }
  });

  let cardGridEl: HTMLDivElement | undefined = $state();

  function libraryScrubLabel(ratio: number): string {
    const n = filteredLibrary.length;
    if (!n) return "";
    const idx = Math.min(n - 1, Math.max(0, Math.round(ratio * (n - 1))));
    const item = filteredLibrary[idx];
    if (item && (sortKey === "title" || sortKey === "album")) {
      const src = sortKey === "title" ? item.title : item.album;
      const ch = [...src.trim()][0]?.toUpperCase() ?? "";
      if (ch) return `${ch} · ${idx + 1} / ${n}`;
    }
    return `${idx + 1} / ${n}`;
  }

  function groupScrubLabel(ratio: number): string {
    const n = groupCards.length;
    if (!n) return "";
    const idx = Math.min(n - 1, Math.max(0, Math.round(ratio * (n - 1))));
    const ch = [...groupCards[idx].name.trim()][0]?.toUpperCase() ?? "";
    return ch ? `${ch} · ${idx + 1} / ${n}` : `${idx + 1} / ${n}`;
  }

  const canReorderPlaylist = $derived(
    activeTab.startsWith("pl:") && !search.trim() && sortKey === "added",
  );

  // Pointer drag-and-drop playlist reordering (virtualizer-aware + edge auto-scroll)
  let dragUids = $state<Set<number> | null>(null);
  let dropIdx = $state<number | null>(null);

  function startPlaylistDrag(e: PointerEvent, t: Item, idx: number) {
    if (!canReorderPlaylist || e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    dragUids = ontargets(t);
    dropIdx = idx;

    let lastClientY = e.clientY;
    let rafId = 0;

    const updateDrop = (clientY: number) => {
      if (!homeListEl) return;
      const rect = homeListEl.getBoundingClientRect();
      // Account for 12px top padding on .home-list
      const yInList = clientY - rect.top + homeListEl.scrollTop - 12;
      const target = Math.max(
        0,
        Math.min(filteredLibrary.length, Math.round(yInList / ROW_STRIDE)),
      );
      dropIdx = target;
    };

    const tickScroll = () => {
      if (!homeListEl || !dragUids) {
        rafId = 0;
        return;
      }
      const rect = homeListEl.getBoundingClientRect();
      const edge = 44;
      let delta = 0;
      if (lastClientY < rect.top + edge) {
        delta = -Math.ceil(((rect.top + edge - lastClientY) / edge) * 14);
      } else if (lastClientY > rect.bottom - edge) {
        delta = Math.ceil(((lastClientY - (rect.bottom - edge)) / edge) * 14);
      }
      if (delta !== 0) {
        homeListEl.scrollTop += delta;
        scrollTop = homeListEl.scrollTop;
        updateDrop(lastClientY);
      }
      rafId = requestAnimationFrame(tickScroll);
    };

    const onMove = (ev: PointerEvent) => {
      lastClientY = ev.clientY;
      updateDrop(ev.clientY);
      if (!rafId) rafId = requestAnimationFrame(tickScroll);
    };

    const onUp = () => {
      if (rafId) cancelAnimationFrame(rafId);
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      if (dragUids && dropIdx !== null) {
        onreorderPlaylist(dragUids, dropIdx);
      }
      dragUids = null;
      dropIdx = null;
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  }

  const removeActionLabel = $derived(
    activeTab === "favorites"
      ? "Remove from Favorites"
      : activeTab.startsWith("pl:")
        ? "Remove from playlist"
        : "Remove from library",
  );
  const clearActionLabel = $derived(
    activeTab === "favorites"
      ? "Clear favorites"
      : activeTab.startsWith("pl:")
        ? "Clear playlist"
        : "Clear library",
  );
  const clearDisabled = $derived(
    activeTab === "favorites"
      ? favorites.size === 0
      : activeTab.startsWith("pl:")
        ? filteredLibrary.length === 0
        : library.length === 0,
  );

  function selectTab(tab: string) {
    activeTab = tab;
    browseGroup = null;
  }
</script>

<section
  class="home-screen glass"
  in:fly={{ y: -12, duration: 220, easing: cubicOut }}
  out:fade={{ duration: 130 }}
>
  <header class="home-header">
    <div class="home-title">
      <h1>Library</h1>
      {#if selection.size > 1}
        <span class="sel-actions">
          <span>{selection.size} selected</span>
          <button class="pill" onclick={onplaySelection}>Play</button>
          <button
            class="pill"
            onclick={() =>
              onaddToQueue(library.filter((t) => selection.has(t.uid)))}
            >Add to queue</button
          >
          <button
            class="pill"
            onclick={() =>
              onopenEditor(library.filter((t) => selection.has(t.uid)))}
            >Edit info</button
          >
          <button class="pill danger" onclick={onremoveSelected}>Remove</button>
          <button class="pill" onclick={ondeselect}>Deselect</button>
        </span>
      {:else if library.length}
        <span class="count">
          {filteredLibrary.length === library.length
            ? `${library.length} song${library.length === 1 ? "" : "s"}`
            : `${filteredLibrary.length} of ${library.length}`}
        </span>
      {/if}
    </div>

    <div class="home-actions">
      <div class="search-box">
        <svg
          class="search-ico"
          viewBox="0 0 24 24"
          width="14"
          height="14"
          fill="none"
          stroke="currentColor"
          stroke-width="2"
          stroke-linecap="round"
          aria-hidden="true"
          ><circle cx="11" cy="11" r="7" /><path d="m20 20-3.5-3.5" /></svg
        >
        <input
          bind:this={filterEl}
          type="text"
          placeholder="Filter songs…"
          aria-label="Filter songs"
          bind:value={search}
        />
        {#if search}
          <button
            class="clear-search"
            aria-label="Clear filter"
            onclick={() => (search = "")}
          >
            <svg
              viewBox="0 0 24 24"
              width="11"
              height="11"
              fill="none"
              stroke="currentColor"
              stroke-width="2.5"
              stroke-linecap="round"
              aria-hidden="true"><path d="M6 6l12 12M18 6 6 18" /></svg
            >
          </button>
        {/if}
      </div>

      <!-- One place to add music, rescan watched folders, or tweak tray setting -->
      <div class="menu-wrap" use:clickOutside={() => (addMenuOpen = false)}>
        <button
          class="pill primary icon"
          aria-haspopup="menu"
          aria-expanded={addMenuOpen}
          disabled={downloading}
          onclick={() => (addMenuOpen = !addMenuOpen)}
        >
          {#if downloading}
            <svg
              class="spin"
              viewBox="0 0 24 24"
              width="14"
              height="14"
              fill="none"
              stroke="currentColor"
              stroke-width="2.5"
              stroke-linecap="round"
              aria-hidden="true"><path d="M12 3a9 9 0 1 0 9 9" /></svg
            >
            Downloading…
          {:else}
            <svg
              viewBox="0 0 24 24"
              width="14"
              height="14"
              fill="none"
              stroke="currentColor"
              stroke-width="2.5"
              stroke-linecap="round"
              aria-hidden="true"><path d="M12 5v14M5 12h14" /></svg
            >
            Add
          {/if}
        </button>
        {#if addMenuOpen}
          <div class="menu glass" role="menu">
            <button
              role="menuitem"
              onclick={() => {
                addMenuOpen = false;
                onaddFiles();
              }}>Files…</button
            >
            <button
              role="menuitem"
              disabled={loading}
              onclick={() => {
                addMenuOpen = false;
                onaddFolder();
              }}>Folder…</button
            >
            {#if watchedFolders.length > 0}
              <button
                role="menuitem"
                disabled={loading}
                onclick={() => {
                  addMenuOpen = false;
                  onrescanFolders();
                }}
              >
                Rescan watched folders ({watchedFolders.length})
              </button>
              <div class="watch-box">
                <div class="watch-head">
                  <span>Scan history</span>
                  <button
                    type="button"
                    class="watch-clear"
                    disabled={loading}
                    onclick={() => onclearWatchedFolders()}
                    title="Erase all remembered folders from rescan history"
                    >Erase history</button
                  >
                </div>
                <ul class="watch-list no-scrollbar">
                  {#each watchedFolders as folder (folder)}
                    <li>
                      <span class="watch-name" title={folder}
                        >{folderLabel(folder)}</span
                      >
                      <button
                        type="button"
                        class="watch-rm"
                        aria-label={`Remove ${folderLabel(folder)} from scan history`}
                        title="Remove from scan history"
                        disabled={loading}
                        onclick={() => onremoveWatchedFolder(folder)}
                        >✕</button
                      >
                    </li>
                  {/each}
                </ul>
              </div>
            {/if}
            <div class="menu-sep"></div>
            <form
              class="menu-yt"
              onsubmit={(e) => {
                e.preventDefault();
                ondownloadFromYt();
              }}
            >
              <label for="yt-input">Download with yt-dlp</label>
              <input
                id="yt-input"
                type="text"
                placeholder="Paste a link or search YouTube…"
                bind:value={ytInput}
              />
              <div class="fmt-row">
                <span class="fmt-label">Format</span>
                <div class="fmt-toggle">
                  <button
                    type="button"
                    class:on={ytFormat === "opus"}
                    onclick={() => (ytFormat = "opus")}>Opus</button
                  >
                  <button
                    type="button"
                    class:on={ytFormat === "mp3"}
                    onclick={() => (ytFormat = "mp3")}>MP3</button
                  >
                </div>
              </div>
              <label class="check">
                <input type="checkbox" bind:checked={embedLyricsPref} />
                <span>Fetch lyrics and embed them in the song file</span>
              </label>
              <button
                class="pill primary"
                type="submit"
                disabled={!ytInput.trim()}>Download</button
              >
            </form>
            <div class="menu-sep"></div>
            <label class="check menu-opt">
              <input type="checkbox" bind:checked={closeToTray} />
              <span>Keep playing in system tray when closed</span>
            </label>
            <label class="check menu-opt">
              <input type="checkbox" bind:checked={animatedEq} />
              <span>Animate playing equalizer bars</span>
            </label>
            <p class="menu-hint">
              Or drop files and folders anywhere in the window.
            </p>
          </div>
        {/if}
      </div>

      <button
        class="pill danger"
        onclick={onclearLibrary}
        disabled={clearDisabled}
        title={clearActionLabel}>{clearActionLabel}</button
      >
    </div>
  </header>

  <!-- Collections & Browse Tabs -->
  <nav class="lib-tabs no-scrollbar" aria-label="Library sections">
    <button
      class="pill"
      class:on={activeTab === "all"}
      onclick={() => selectTab("all")}>All</button
    >
    <button
      class="pill"
      class:on={activeTab === "favorites"}
      onclick={() => selectTab("favorites")}
    >
      ♥ Favorites {#if favorites.size}<span class="tab-cnt"
          >{favorites.size}</span
        >{/if}
    </button>
    <button
      class="pill"
      class:on={activeTab === "albums"}
      onclick={() => selectTab("albums")}>Albums</button
    >
    <button
      class="pill"
      class:on={activeTab === "artists"}
      onclick={() => selectTab("artists")}>Artists</button
    >

    {#if playlists.length}
      <span class="tab-div"></span>
    {/if}

    {#each playlists as pl (pl.id)}
      {@const tabKey = `pl:${pl.id}`}
      <span class="pl-chip" class:on={activeTab === tabKey}>
        <button class="pl-tab" onclick={() => selectTab(tabKey)}>
          {pl.name}
          <span class="tab-cnt">{pl.paths.length}</span>
        </button>
        {#if activeTab === tabKey}
          <button
            class="pl-del"
            title="Delete playlist"
            aria-label="Delete playlist {pl.name}"
            onclick={() => ondeletePlaylist(pl.id)}>✕</button
          >
        {/if}
      </span>
    {/each}

    {#if creatingPlaylist}
      <form
        class="pl-new-form"
        use:clickOutside={cancelPlaylist}
        onsubmit={(e) => {
          e.preventDefault();
          submitPlaylist();
        }}
      >
        <input
          type="text"
          class:dup={duplicatePlaylist}
          placeholder="Playlist name…"
          title={duplicatePlaylist
            ? "A playlist with this name already exists"
            : ""}
          bind:value={newPlaylistName}
          use:autofocus
          onkeydown={(e) => {
            if (e.key === "Escape") {
              e.stopPropagation();
              cancelPlaylist();
            }
          }}
        />
        <button
          type="submit"
          class="pill primary"
          disabled={!newPlaylistName.trim() || duplicatePlaylist}
          title={duplicatePlaylist
            ? "A playlist with this name already exists"
            : "Create playlist"}>Add</button
        >
        <button
          type="button"
          class="pill round"
          title="Cancel (Esc)"
          aria-label="Cancel creating playlist"
          onclick={cancelPlaylist}>✕</button
        >
      </form>
    {:else}
      <button
        class="pill"
        onclick={() => (creatingPlaylist = true)}
        title="Create a new playlist">+ Playlist</button
      >
    {/if}
  </nav>

  {#if browseGroup !== null}
    <div class="crumb-row">
      <button class="pill" onclick={() => (browseGroup = null)}>
        ← Back to {activeTab === "albums" ? "Albums" : "Artists"}
      </button>
      <span class="crumb-title">{browseGroup}</span>
    </div>
  {/if}

  {#if loading}
    <div class="progress-banner">
      <span>
        {#if scanProgress && scanProgress.total > 0}
          Reading audio files… {scanProgress.done} / {scanProgress.total}
        {:else}
          Reading audio files…
        {/if}
      </span>
      {#if scanProgress && scanProgress.total > 0}
        <div class="pbar">
          <div
            class="pfill"
            style:width="{Math.min(
              100,
              (scanProgress.done / scanProgress.total) * 100,
            )}%"
          ></div>
        </div>
      {/if}
    </div>
  {/if}

  {#if downloading}
    <div class="progress-banner">
      <div class="dl-head">
        <span>
          {downloadProgress?.stage ??
            "Downloading… this needs yt-dlp and ffmpeg installed."}
        </span>
        <button class="pill danger" onclick={oncancelDownload}>Cancel</button>
      </div>
      {#if downloadProgress?.percent != null}
        <div class="pbar">
          <div
            class="pfill"
            style:width="{Math.min(100, downloadProgress.percent)}%"
          ></div>
        </div>
      {/if}
    </div>
  {/if}

  {#if showBrowseGrid}
    <div class="list-wrap">
      <div id="library-grid" class="card-grid no-scrollbar" bind:this={cardGridEl}>
        {#each groupCards as g (g.name)}
          <button
            class="group-card"
            use:lazyCover={{
              track: g.sample,
              hasCover: hasThumb,
              load: onensureThumb,
            }}
            onclick={() => (browseGroup = g.name)}
          >
            <div class="card-art">
              {#if thumbs[coverKey(g.sample)]}
                <img src={thumbs[coverKey(g.sample)]} alt="" />
              {:else}
                <div class="card-ph">♪</div>
              {/if}
            </div>
            <b title={g.name}>{g.name}</b>
            <small>
              {#if g.sub}{g.sub} · {/if}{g.count} song{g.count === 1 ? "" : "s"}
            </small>
          </button>
        {:else}
          <div class="empty">
            Your library is empty.<br />Use Add to import files, a folder or a
            yt-dlp download.
          </div>
        {/each}
      </div>
      <GlassScrollbar
        target={cardGridEl}
        controlsId="library-grid"
        itemCount={groupCards.length}
        labelForRatio={groupScrubLabel}
      />
    </div>
  {:else}
    {#if filteredLibrary.length > 0}
      <div class="table-head" class:playlist-dnd={canReorderPlaylist}>
        <button
          class="th col-num"
          onclick={() => onsortBy("added")}
          title="Original order"
          aria-label="Original order">#</button
        >
        <button
          class="th col-main"
          class:on={sortKey === "title"}
          onclick={() => onsortBy("title")}
          aria-label="Sort by title"
          >Title {#if sortKey === "title"}<svg
              class="sort-ico"
              class:desc={sortDir === "desc"}
              viewBox="0 0 24 24"
              width="10"
              height="10"
              fill="none"
              stroke="currentColor"
              stroke-width="3"
              stroke-linecap="round"
              stroke-linejoin="round"
              aria-hidden="true"><path d="m6 15 6-6 6 6" /></svg
            >{/if}</button
        >
        <button
          class="th col-album"
          class:on={sortKey === "album"}
          onclick={() => onsortBy("album")}
          aria-label="Sort by album"
          >Album {#if sortKey === "album"}<svg
              class="sort-ico"
              class:desc={sortDir === "desc"}
              viewBox="0 0 24 24"
              width="10"
              height="10"
              fill="none"
              stroke="currentColor"
              stroke-width="3"
              stroke-linecap="round"
              stroke-linejoin="round"
              aria-hidden="true"><path d="m6 15 6-6 6 6" /></svg
            >{/if}</button
        >
        <button
          class="th col-dur"
          class:on={sortKey === "time"}
          onclick={() => onsortBy("time")}
          aria-label="Sort by time"
          >Time {#if sortKey === "time"}<svg
              class="sort-ico"
              class:desc={sortDir === "desc"}
              viewBox="0 0 24 24"
              width="10"
              height="10"
              fill="none"
              stroke="currentColor"
              stroke-width="3"
              stroke-linecap="round"
              stroke-linejoin="round"
              aria-hidden="true"><path d="m6 15 6-6 6 6" /></svg
            >{/if}</button
        >
        <span class="col-act"></span>
      </div>
    {/if}

    <div class="list-wrap">
      <ul
        id="library-list"
        class="home-list no-scrollbar"
        class:playlist-dnd={canReorderPlaylist}
        class:reordering={dragUids !== null}
        role="listbox"
        aria-multiselectable="true"
        aria-label="Library"
        tabindex="0"
        bind:this={homeListEl}
        onscroll={() => {
          if (homeListEl) scrollTop = homeListEl.scrollTop;
        }}
        onkeydown={onlistKey}
      >
      {#if filteredLibrary.length > 0}
        {#if topPad > 0}
          <li class="spacer" style:height="{topPad}px" aria-hidden="true"></li>
        {/if}
        {#each visibleSlice as t, offset (t.uid)}
          {@const i = startIdx + offset}
          {@const isFav = favorites.has(t.path)}
          <li
            class:active={t.uid === currentId}
            class:selected={selection.has(t.uid)}
            class:cursor={t.uid === cursor}
            class:dragging-row={dragUids?.has(t.uid) ?? false}
            class:drop-before={dropIdx === i}
            class:drop-after={dropIdx === filteredLibrary.length &&
              i === filteredLibrary.length - 1}
            data-uid={t.uid}
            use:lazyCover={{
              track: t,
              hasCover: hasThumb,
              load: onensureThumb,
            }}
          >
            <!-- svelte-ignore a11y_click_events_have_key_events, a11y_interactive_supports_focus -->
            <div
              class="home-row"
              role="option"
              aria-selected={selection.has(t.uid)}
              onclick={(e) => onrowClick(e, t)}
              ondblclick={() => onplayFromLibrary(t.uid)}
              oncontextmenu={(e) => onopenContext(e, t, "library")}
            >
              <span class="col-num">
                {#if canReorderPlaylist}
                  <span
                    class="drag-handle"
                    title="Drag to reorder playlist"
                    aria-hidden="true"
                    onpointerdown={(e) => startPlaylistDrag(e, t, i)}>⋮⋮</span
                  >
                {/if}
                {#if t.uid === currentId && playing}
                  <span
                    class="eq"
                    class:animated={animatedEq}
                    aria-hidden="true"><i></i><i></i><i></i></span
                  >
                {:else}
                  <span class="row-idx">{i + 1}</span>
                {/if}
              </span>

              <div class="col-main">
                {#if thumbs[coverKey(t)]}
                  <img src={thumbs[coverKey(t)]} alt="" />
                {:else}
                  <div class="ph"></div>
                {/if}
                <div class="meta-text">
                  <b>{t.title}</b>
                  <small>{t.artist}</small>
                </div>
              </div>

              <span class="col-album">{t.album}</span>
              <span class="col-dur">{fmt(t.duration)}</span>

              <div class="col-act">
                <button
                  class="fav-btn"
                  class:on={isFav}
                  title={isFav ? "Remove from Favorites" : "Add to Favorites"}
                  aria-label={isFav
                    ? "Remove from Favorites"
                    : "Add to Favorites"}
                  onclick={(e) => {
                    e.stopPropagation();
                    ontoggleFavorite([t]);
                  }}>{isFav ? "♥" : "♡"}</button
                >
                <div class="row-actions">
                  <button
                    class="mini-btn"
                    title="Play from here"
                    aria-label="Play from here"
                    onclick={(e) => {
                      e.stopPropagation();
                      onplayFromLibrary(t.uid);
                    }}>▶</button
                  >
                  <button
                    class="mini-btn"
                    title="Add to queue"
                    aria-label="Add to queue"
                    onclick={(e) => {
                      e.stopPropagation();
                      onaddToQueue(ontargetItems(t));
                    }}>+</button
                  >
                  <button
                    class="mini-btn"
                    title="Edit info & cover (F2)"
                    aria-label="Edit info"
                    onclick={(e) => {
                      e.stopPropagation();
                      onopenEditor(ontargetItems(t));
                    }}
                  >
                    <svg
                      viewBox="0 0 24 24"
                      width="12"
                      height="12"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="2"
                      stroke-linecap="round"
                      stroke-linejoin="round"
                      aria-hidden="true"
                      ><path d="M12 20h9" /><path
                        d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"
                      /></svg
                    >
                  </button>
                  <button
                    class="mini-btn danger"
                    title="{removeActionLabel} (Del)"
                    aria-label={removeActionLabel}
                    onclick={(e) => {
                      e.stopPropagation();
                      onremoveRow(ontargets(t));
                    }}>✕</button
                  >
                </div>
              </div>
            </div>
          </li>
        {/each}
        {#if bottomPad > 0}
          <li
            class="spacer"
            style:height="{bottomPad}px"
            aria-hidden="true"
          ></li>
        {/if}
      {:else if !loading}
        <li class="empty-wrap">
          <div class="empty">
            {#if search}
              No songs match “{search}”.
            {:else if activeTab === "favorites"}
              No favorite songs yet.<br />Click ♡ on any song or right-click to
              add it to Favorites.
            {:else if activeTab.startsWith("pl:")}
              This playlist is empty.<br />Right-click any song in your library
              to add it here.
            {:else}
              Your library is empty.<br />Use Add to import files, a folder or a
              yt-dlp download, or drop music anywhere in the window.
            {/if}
          </div>
        </li>
      {/if}
      </ul>
      <GlassScrollbar
        target={homeListEl}
        controlsId="library-list"
        itemCount={filteredLibrary.length}
        labelForRatio={libraryScrubLabel}
      />
    </div>
  {/if}
</section>

<style>
  .home-screen {
    display: flex;
    flex-direction: column;
    padding: 20px 24px;
    box-sizing: border-box;
    overflow: hidden;
  }
  .home-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    margin-bottom: 12px;
    flex-wrap: wrap;
  }
  .home-title {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  .home-title h1 {
    margin: 0;
    font-size: 22px;
    font-weight: 600;
    letter-spacing: -0.01em;
  }
  .home-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .sel-actions {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
  }
  .lib-tabs {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-bottom: 12px;
    overflow-x: auto;
    flex-shrink: 0;
    padding-bottom: 2px;
  }
  .tab-cnt {
    opacity: 0.6;
    margin-left: 3px;
    font-size: 11px;
  }
  .tab-div {
    width: 1px;
    height: 18px;
    background: rgba(255, 255, 255, 0.14);
    margin: 0 2px;
    flex: none;
  }
  .pl-chip {
    display: inline-flex;
    align-items: center;
    background: rgba(255, 255, 255, 0.1);
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 99px;
    flex: none;
  }
  .pl-chip.on {
    background: rgba(255, 255, 255, 0.25);
    border-color: rgba(255, 255, 255, 0.4);
  }
  .pl-tab {
    background: none;
    border: 0;
    padding: 5px 12px;
    font-size: 12px;
    cursor: pointer;
    white-space: nowrap;
  }
  .pl-del {
    background: none;
    border: 0;
    padding: 4px 8px 4px 0;
    font-size: 10px;
    opacity: 0.65;
    cursor: pointer;
  }
  .pl-del:hover {
    opacity: 1;
    color: #ff9a9a;
  }
  .pl-new-form {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex: none;
  }
  .pl-new-form input {
    background: rgba(0, 0, 0, 0.28);
    border: 1px solid rgba(255, 255, 255, 0.24);
    border-radius: 99px;
    padding: 4px 10px;
    color: #fff;
    font: inherit;
    font-size: 12px;
    width: 130px;
    outline: none;
  }
  .pl-new-form input.dup {
    border-color: rgba(255, 110, 110, 0.8);
  }
  .crumb-row {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-bottom: 10px;
    flex-shrink: 0;
  }
  .crumb-title {
    font-size: 15px;
    font-weight: 600;
  }
  .progress-banner {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 12px;
    margin-bottom: 10px;
    border-radius: 12px;
    background: rgba(255, 255, 255, 0.08);
    font-size: 12px;
    flex-shrink: 0;
  }
  .dl-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .pbar {
    height: 4px;
    border-radius: 99px;
    background: rgba(255, 255, 255, 0.16);
    overflow: hidden;
  }
  .pfill {
    height: 100%;
    background: #fff;
    border-radius: 99px;
    transition: width 0.15s ease;
  }
  .list-wrap {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .card-grid {
    flex: 1;
    overflow-y: auto;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(148px, 1fr));
    gap: 12px;
    align-content: start;
    padding: 6px 18px 14px 2px;
  }
  .group-card {
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.1);
    border-radius: 16px;
    padding: 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    text-align: left;
    cursor: pointer;
    transition:
      background 0.16s,
      transform 0.16s;
  }
  .group-card:hover {
    background: rgba(255, 255, 255, 0.13);
    transform: translateY(-2px);
  }
  .card-art {
    width: 100%;
    aspect-ratio: 1;
    border-radius: 10px;
    overflow: hidden;
    background: rgba(255, 255, 255, 0.1);
  }
  .card-art img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .card-ph {
    width: 100%;
    height: 100%;
    display: grid;
    place-items: center;
    font-size: 28px;
    opacity: 0.35;
  }
  .group-card b,
  .group-card small {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .group-card b {
    font-size: 13px;
  }
  .group-card small {
    font-size: 11px;
    opacity: 0.6;
  }
  .search-box {
    position: relative;
    display: flex;
    align-items: center;
    background: rgba(0, 0, 0, 0.22);
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 99px;
    padding: 0 12px;
    height: 30px;
    width: 210px;
    transition:
      border-color 0.18s,
      background 0.18s;
  }
  .search-box:focus-within {
    border-color: rgba(255, 255, 255, 0.4);
    background: rgba(0, 0, 0, 0.34);
  }
  .search-ico {
    font-size: 13px;
    opacity: 0.5;
    margin-right: 6px;
    pointer-events: none;
  }
  .search-box input {
    background: none;
    border: none;
    outline: none;
    color: #fff;
    font: inherit;
    font-size: 12px;
    width: 100%;
  }
  .search-box input::placeholder {
    color: rgba(255, 255, 255, 0.45);
  }
  .clear-search {
    background: none;
    border: none;
    padding: 0 0 0 4px;
    font-size: 11px;
    opacity: 0.55;
    cursor: pointer;
  }
  .clear-search:hover {
    opacity: 1;
  }
  .menu-wrap {
    position: relative;
  }
  .menu {
    position: absolute;
    top: calc(100% + 8px);
    right: 0;
    z-index: 30;
    width: 290px;
    padding: 8px;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: 2px;
    border-radius: 16px;
    background: rgba(28, 28, 42, 0.92);
    transform-origin: top right;
    animation: pop-in 0.18s cubic-bezier(0.22, 1, 0.36, 1);
  }
  .menu > button {
    background: none;
    border: 0;
    text-align: left;
    padding: 9px 12px;
    border-radius: 10px;
    font-size: 13px;
    cursor: pointer;
  }
  .menu > button:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.12);
  }
  .menu > button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .watch-box {
    margin: 2px 4px 2px;
    padding: 6px 8px;
    border-radius: 10px;
    background: rgba(255, 255, 255, 0.05);
    border: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .watch-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 11px;
  }
  .watch-head > span {
    font-weight: 600;
    opacity: 0.55;
  }
  .watch-clear {
    background: none;
    border: 0;
    padding: 2px 6px;
    border-radius: 6px;
    font-size: 11px;
    color: rgba(255, 160, 160, 0.9);
    cursor: pointer;
  }
  .watch-clear:hover:not(:disabled) {
    background: rgba(255, 110, 110, 0.16);
    color: #ffd0d0;
  }
  .watch-clear:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .watch-list {
    list-style: none;
    margin: 0;
    padding: 0;
    max-height: 108px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .watch-list li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 3px 4px;
    border-radius: 7px;
    font-size: 12px;
  }
  .watch-list li:hover {
    background: rgba(255, 255, 255, 0.07);
  }
  .watch-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    opacity: 0.85;
  }
  .watch-rm {
    flex: none;
    background: none;
    border: 0;
    width: 20px;
    height: 20px;
    border-radius: 999px;
    display: grid;
    place-items: center;
    font-size: 10px;
    opacity: 0.55;
    cursor: pointer;
  }
  .watch-rm:hover:not(:disabled) {
    opacity: 1;
    background: rgba(255, 110, 110, 0.22);
  }
  .watch-rm:disabled {
    opacity: 0.3;
    cursor: default;
  }
  .menu-sep {
    height: 1px;
    margin: 6px 4px;
    background: rgba(255, 255, 255, 0.1);
  }
  .menu-yt {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 4px 4px 6px;
  }
  .menu-yt > label {
    font-size: 11px;
    font-weight: 600;
    opacity: 0.55;
  }
  .menu-yt input[type="text"] {
    background: rgba(0, 0, 0, 0.28);
    border: 1px solid rgba(255, 255, 255, 0.16);
    border-radius: 10px;
    padding: 8px 10px;
    color: #fff;
    font: inherit;
    font-size: 12px;
    outline: none;
  }
  .menu-yt input[type="text"]:focus {
    border-color: rgba(255, 255, 255, 0.4);
  }
  .menu-yt .pill {
    align-self: flex-end;
  }
  .fmt-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .fmt-label {
    font-size: 11px;
    opacity: 0.65;
  }
  .fmt-toggle {
    display: inline-flex;
    background: rgba(0, 0, 0, 0.28);
    border-radius: 8px;
    padding: 2px;
    gap: 2px;
  }
  .fmt-toggle button {
    background: none;
    border: 0;
    padding: 3px 10px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 600;
    opacity: 0.6;
    cursor: pointer;
  }
  .fmt-toggle button.on {
    background: rgba(255, 255, 255, 0.22);
    opacity: 1;
  }
  .menu-opt {
    padding: 4px 8px;
  }
  .table-head {
    display: grid;
    grid-template-columns: 36px minmax(0, 1.6fr) minmax(0, 1fr) 56px 156px;
    align-items: center;
    gap: 12px;
    padding: 0 28px 8px 12px;
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: rgba(255, 255, 255, 0.5);
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    margin-bottom: 6px;
    user-select: none;
    flex-shrink: 0;
  }
  .table-head .th {
    background: none;
    border: 0;
    padding: 0;
    margin: 0;
    color: inherit;
    font: inherit;
    letter-spacing: inherit;
    text-transform: inherit;
    opacity: 1;
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    justify-content: flex-start;
    text-align: left;
    white-space: nowrap;
  }
  .table-head .th.col-num {
    justify-content: center;
  }
  .table-head .th.col-dur {
    justify-content: flex-end;
  }
  .table-head .th:hover,
  .table-head .th.on {
    color: #fff;
  }
  .sort-ico {
    flex: none;
    transition: transform 0.15s;
  }
  .sort-ico.desc {
    transform: rotate(180deg);
  }
  .home-list {
    list-style: none;
    padding: 0;
    padding-block: 12px;
    padding-right: 16px;
    margin: 0;
    overflow-y: auto;
    overflow-x: hidden;
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
    position: relative;
    outline: none;
    mask-image: linear-gradient(
      to bottom,
      transparent 0,
      #000 12px,
      #000 calc(100% - 12px),
      transparent 100%
    );
  }
  .spacer {
    flex: none;
    pointer-events: none;
  }
  .empty-wrap {
    margin: auto;
  }
  .table-head.playlist-dnd,
  .home-list.playlist-dnd .home-row {
    grid-template-columns: 52px minmax(0, 1.6fr) minmax(0, 1fr) 56px 156px;
  }
  .home-list.reordering {
    cursor: grabbing;
  }
  .home-list li {
    position: relative;
  }
  .home-list li.dragging-row {
    opacity: 0.45;
  }
  .home-list li.drop-before::before {
    content: "";
    position: absolute;
    left: 12px;
    right: 12px;
    top: -1px;
    height: 2px;
    border-radius: 2px;
    background: #fff;
    box-shadow: 0 0 8px rgba(255, 255, 255, 0.85);
    z-index: 2;
    pointer-events: none;
  }
  .home-list li.drop-after::after {
    content: "";
    position: absolute;
    left: 12px;
    right: 12px;
    bottom: -1px;
    height: 2px;
    border-radius: 2px;
    background: #fff;
    box-shadow: 0 0 8px rgba(255, 255, 255, 0.85);
    z-index: 2;
    pointer-events: none;
  }
  .drag-handle {
    font-size: 11px;
    letter-spacing: -2px;
    opacity: 0.28;
    cursor: grab;
    padding: 8px 4px;
    margin-left: -4px;
    user-select: none;
    flex: none;
  }
  .home-row:hover .drag-handle {
    opacity: 0.78;
  }
  .drag-handle:active {
    cursor: grabbing;
  }
  .home-row {
    display: grid;
    grid-template-columns: 36px minmax(0, 1.6fr) minmax(0, 1fr) 56px 156px;
    align-items: center;
    gap: 12px;
    height: 56px;
    padding: 0 12px;
    border-radius: 14px;
    cursor: pointer;
    border: 1px solid transparent;
    user-select: none;
    box-sizing: border-box;
  }
  .home-row:hover {
    background: rgba(255, 255, 255, 0.08);
  }
  .home-list li.active .home-row {
    background: rgba(255, 255, 255, 0.16);
    box-shadow: inset 3px 0 0 #fff;
  }
  .home-list li.selected .home-row {
    background: rgba(255, 255, 255, 0.12);
  }
  .home-list li.active.selected .home-row {
    background: rgba(255, 255, 255, 0.24);
  }
  .home-list li.cursor .home-row {
    border-color: rgba(255, 255, 255, 0.36);
  }
  .home-list li img {
    width: 40px;
    height: 40px;
    border-radius: 10px;
    object-fit: cover;
    background: rgba(255, 255, 255, 0.12);
    flex: none;
  }
  .col-num {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 2px;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    text-align: center;
  }
  .row-idx {
    opacity: 0.5;
  }
  .col-main {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
  }
  .col-album {
    font-size: 13px;
    opacity: 0.65;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .col-dur {
    font-size: 12px;
    opacity: 0.6;
    font-variant-numeric: tabular-nums;
    text-align: right;
  }
  .col-act {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 4px;
  }
  .fav-btn {
    background: none;
    border: 0;
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    font-size: 13px;
    cursor: pointer;
    opacity: 0;
    transition:
      opacity 0.15s,
      transform 0.15s;
  }
  .fav-btn.on {
    opacity: 1;
    color: #ff6b8a;
  }
  .home-row:hover .fav-btn,
  .home-list li.cursor .fav-btn {
    opacity: 0.75;
  }
  .fav-btn:hover {
    opacity: 1;
    transform: scale(1.15);
  }
  .home-row:hover :global(.row-actions),
  .home-list li.cursor :global(.row-actions) {
    display: flex;
  }
  .eq {
    display: inline-flex;
    align-items: flex-end;
    gap: 2px;
    height: 12px;
    contain: layout style paint;
  }
  .eq i {
    width: 3px;
    height: 55%;
    background: #fff;
    border-radius: 2px;
  }
  .eq i:nth-child(2) {
    height: 100%;
  }
  .eq i:nth-child(3) {
    height: 72%;
  }
  .eq.animated i {
    height: 100%;
    transform-origin: bottom;
    animation: eq 0.9s ease-in-out infinite;
  }
  .eq.animated i:nth-child(2) {
    animation-delay: 0.15s;
  }
  .eq.animated i:nth-child(3) {
    animation-delay: 0.3s;
  }
  :global(main.app-hidden) .eq.animated i {
    animation: none;
  }
  @media (prefers-reduced-motion: reduce) {
    .eq.animated i {
      animation: none;
    }
  }
  @media (max-width: 999px) {
    .table-head,
    .home-row {
      grid-template-columns: 32px minmax(0, 1fr) 52px 144px;
    }
    .table-head.playlist-dnd,
    .home-list.playlist-dnd .home-row {
      grid-template-columns: 48px minmax(0, 1fr) 52px 144px;
    }
    .col-album {
      display: none;
    }
  }
</style>

<script lang="ts">
  import { onMount, tick } from "svelte";
  import { crossfade } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { open, save } from "@tauri-apps/plugin-dialog";
  import "#lib/styles/app.css";
  import {
    AUDIO_EXTS,
    AUDIO_RE,
    coverKey,
    parseLyricsText,
    type Collections,
    type DownloadProgress,
    type Editor,
    type Item,
    type Line,
    type Meta,
    type Playlist,
    type ScanProgress,
    type Session,
    type Snapshot,
    type SortKey,
    type Toast,
  } from "#lib/types.ts";
  import LibraryView from "#lib/components/LibraryView.svelte";
  import NowPlayingView from "#lib/components/NowPlayingView.svelte";
  import PlayerBar from "#lib/components/PlayerBar.svelte";
  import ShortcutsModal from "#lib/components/ShortcutsModal.svelte";
  import MetadataEditor from "#lib/components/MetadataEditor.svelte";
  import ContextMenu from "#lib/components/ContextMenu.svelte";

  const [send, receive] = crossfade({
    duration: 260,
    easing: cubicOut,
    fallback(node) {
      const style = getComputedStyle(node);
      const transform = style.transform === "none" ? "" : style.transform;
      return {
        duration: 180,
        easing: cubicOut,
        css: (t) =>
          `transform: ${transform} scale(${0.94 + 0.06 * t}); opacity: ${t}`,
      };
    },
  });

  const UI_KEY = "glassplayer.ui";
  const MAX_THUMBS = 300;
  const LIB_ROW_STRIDE = 58;

  const saved = (() => {
    try {
      return JSON.parse(localStorage.getItem(UI_KEY) ?? "{}");
    } catch {
      return {};
    }
  })();

  let nextUid = 0;
  const wrap = (m: Meta): Item => ({ ...m, uid: ++nextUid });

  let view = $state<"home" | "room">("home");
  let search = $state("");
  let ytInput = $state("");
  let ytFormat = $state<"opus" | "mp3">(
    saved.ytFormat === "mp3" ? "mp3" : "opus",
  );
  let downloading = $state(false);
  let downloadProgress = $state<DownloadProgress | null>(null);
  let scanProgress = $state<ScanProgress | null>(null);
  let addMenuOpen = $state(false);
  let lyricsBusy = $state(false);
  let embedLyricsPref = $state<boolean>(saved.embedLyrics ?? false);
  let closeToTray = $state<boolean>(saved.closeToTray ?? true);
  let animatedEq = $state<boolean>(saved.animatedEq ?? true);
  let lyricDelays = $state<Record<string, number>>(saved.lyricDelays ?? {});
  let lyricsSource = $state<"embedded" | "file" | null>(null);

  let library = $state<Item[]>([]);
  let libraryReady = $state(false);
  let watchedFolders = $state<string[]>([]);
  let favorites = $state<Set<string>>(new Set());
  let playlists = $state<Playlist[]>([]);
  let collectionsReady = $state(false);
  let activeTab = $state<string>("all");
  let browseGroup = $state<string | null>(null);

  let queue = $state<Item[]>([]);
  let sortKey = $state<SortKey>(
    ["title", "album", "time"].includes(saved.sortKey)
      ? saved.sortKey
      : "added",
  );
  let sortDir = $state<"asc" | "desc">(
    saved.sortDir === "desc" ? "desc" : "asc",
  );
  let editor = $state<Editor | null>(null);
  let showRemaining = $state<boolean>(saved.showRemaining ?? false);
  let ctx = $state<{ x: number; y: number; scope: "library" | "queue" } | null>(
    null,
  );
  let originalQueue = $state<Item[]>([]);
  let currentId = $state<number | null>(null);
  let selection = $state<Set<number>>(new Set());
  let anchor = $state<number | null>(null);
  let cursor = $state<number | null>(null);

  let showLeft = $state<boolean>(saved.showLeft ?? true);
  let showRight = $state<boolean>(saved.showRight ?? true);
  let rightTab = $state<"meta" | "lrc">(
    saved.rightTab === "lrc" ? "lrc" : "meta",
  );
  let winW = $state(1200);

  let playing = $state(false);
  let stopped = $state(true);
  let restoredSeekPos = $state<number | null>(null);
  let shuffle = $state(false);
  let repeat = $state<"off" | "all" | "one">(
    ["off", "all", "one"].includes(saved.repeat) ? saved.repeat : "off",
  );
  let volume = $state(
    typeof saved.volume === "number" && Number.isFinite(saved.volume)
      ? Math.max(0, Math.min(1, saved.volume))
      : 0.8,
  );
  let prevVolume = $state(0.8);
  let elapsed = $state(0);
  let loading = $state(false);
  let dragging = $state(false);
  let dragPos = $state(0);
  let hoverPos = $state<number | null>(null);
  let volHover = $state(false);
  let volDrag = $state(false);
  let volFlash = $state(false);
  let volTimer: ReturnType<typeof setTimeout> | undefined;
  let showHelp = $state(false);

  // Lightweight 96x96 JPEG thumbnails for list rows + full-resolution hero artwork for active track
  let thumbs = $state<Record<string, string | null>>({});
  const thumbLru: string[] = [];
  const pendingThumbs = new Set<string>();
  let heroCover = $state<string | null>(null);
  let heroCoverPath = "";

  let lyrics = $state<Line[]>([]);
  let lyricsRaw = $state<string>("");
  let synced = $state(false);
  let toast = $state<Toast | null>(null);
  let toastTimer: ReturnType<typeof setTimeout> | undefined;
  let trackEl: HTMLDivElement | undefined = $state();
  let queueListEl: HTMLUListElement | undefined = $state();
  let homeListEl: HTMLUListElement | undefined = $state();
  let filterEl: HTMLInputElement | undefined = $state();
  let lyricsEl: HTMLElement | undefined = $state();

  const narrow = $derived(winW < 1000);
  const index = $derived(
    currentId === null ? -1 : queue.findIndex((t) => t.uid === currentId),
  );
  const current = $derived(index >= 0 ? queue[index] : null);
  const inspected = $derived(
    (cursor !== null ? library.find((t) => t.uid === cursor) : null) ?? current,
  );
  const nextTrack = $derived.by(() => {
    if (!queue.length || index < 0 || stopped) return null;
    if (repeat === "one") return queue[index];
    if (index + 1 < queue.length) return queue[index + 1];
    if (repeat === "all") return queue[0];
    return null;
  });
  const cover = $derived(
    current ? (heroCover ?? thumbs[coverKey(current)] ?? null) : null,
  );
  // Backdrop is blurred 70px anyway — prefer the 96x96 thumb to save GPU texture RAM
  const bgCover = $derived(
    current ? (thumbs[coverKey(current)] ?? heroCover ?? null) : null,
  );
  let docHidden = $state(false);
  const shown = $derived(dragging ? dragPos : elapsed);
  const progress = $derived(
    current && current.duration > 0
      ? Math.min(100, (shown / current.duration) * 100)
      : 0,
  );

  const activePlaylistId = $derived(
    activeTab.startsWith("pl:") ? activeTab.slice(3) : null,
  );

  const collator = new Intl.Collator(undefined, {
    numeric: true,
    sensitivity: "base",
  });

  // Scope library by active tab (All / Favorites / Album drilldown / Artist drilldown / Playlist)
  const scopedLibrary = $derived.by(() => {
    if (activeTab === "favorites") {
      return library.filter((t) => favorites.has(t.path));
    }
    if (activeTab === "albums" && browseGroup !== null) {
      return library.filter((t) => t.album === browseGroup);
    }
    if (activeTab === "artists" && browseGroup !== null) {
      return library.filter((t) => t.artist === browseGroup);
    }
    if (activePlaylistId) {
      const pl = playlists.find((p) => p.id === activePlaylistId);
      if (!pl) return [];
      const byPath = new Map(library.map((t) => [t.path, t]));
      const ordered: Item[] = [];
      for (const p of pl.paths) {
        const item = byPath.get(p);
        if (item) ordered.push(item);
      }
      return ordered;
    }
    return library;
  });

  const sortedLibrary = $derived.by(() => {
    if (sortKey === "added") return scopedLibrary;
    const dir = sortDir === "asc" ? 1 : -1;
    const cmp = (a: Item, b: Item) =>
      sortKey === "title"
        ? collator.compare(a.title, b.title)
        : sortKey === "album"
          ? collator.compare(a.album, b.album) ||
            (a.track ?? 0) - (b.track ?? 0) ||
            collator.compare(a.title, b.title)
          : a.duration - b.duration;
    return [...scopedLibrary].sort((a, b) => dir * cmp(a, b) || a.uid - b.uid);
  });

  const filteredLibrary = $derived.by(() => {
    const q = search.trim().toLowerCase();
    if (!q) return sortedLibrary;
    return sortedLibrary.filter(
      (t) =>
        t.title.toLowerCase().includes(q) ||
        t.artist.toLowerCase().includes(q) ||
        t.album.toLowerCase().includes(q),
    );
  });

  function sortBy(key: SortKey) {
    if (key === "added") {
      sortKey = "added";
      sortDir = "asc";
    } else if (sortKey !== key) {
      sortKey = key;
      sortDir = "asc";
    } else if (sortDir === "asc") {
      sortDir = "desc";
    } else {
      sortKey = "added";
      sortDir = "asc";
    }
  }

  // Persist UI preferences
  $effect(() => {
    const data = {
      showLeft,
      showRight,
      rightTab,
      volume,
      repeat,
      ytFormat,
      closeToTray,
      animatedEq,
      embedLyrics: embedLyricsPref,
      lyricDelays,
      sortKey,
      sortDir,
      showRemaining,
    };
    try {
      localStorage.setItem(UI_KEY, JSON.stringify(data));
    } catch {}
  });

  // Sync close-to-tray preference to Rust
  $effect(() => {
    invoke("set_close_to_tray", { enabled: closeToTray }).catch(() => {});
  });

  // Persist imported library paths across restarts (debounced)
  let saveLibTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    if (!libraryReady) return;
    const paths = library.map((t) => t.path);
    clearTimeout(saveLibTimer);
    saveLibTimer = setTimeout(() => {
      invoke("save_library", { paths }).catch(() => {});
    }, 300);
    return () => clearTimeout(saveLibTimer);
  });

  // Persist favorites & playlists (debounced)
  let saveColTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    if (!collectionsReady) return;
    const payload: Collections = {
      favorites: [...favorites],
      playlists: playlists.map((p) => ({
        id: p.id,
        name: p.name,
        paths: [...p.paths],
      })),
    };
    clearTimeout(saveColTimer);
    saveColTimer = setTimeout(() => {
      invoke("save_collections", { collections: payload }).catch(() => {});
    }, 250);
    return () => clearTimeout(saveColTimer);
  });

  // Persist playback session (queue, active song, position, shuffle, repeat)
  let saveSessTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    if (!libraryReady) return;
    const payload: Session = {
      queue_paths: queue.map((t) => t.path),
      current_path: current?.path ?? null,
      pos: Math.floor(elapsed),
      shuffle,
      repeat,
    };
    clearTimeout(saveSessTimer);
    saveSessTimer = setTimeout(() => {
      invoke("save_session", { session: payload }).catch(() => {});
    }, 600);
    return () => clearTimeout(saveSessTimer);
  });

  // Load full-resolution hero cover whenever the active track changes
  $effect(() => {
    const t = current;
    if (!t) {
      heroCover = null;
      heroCoverPath = "";
      return;
    }
    if (heroCoverPath === t.path) return;
    heroCoverPath = t.path;
    const targetPath = t.path;
    invoke<string | null>("get_cover", { path: targetPath })
      .then((c) => {
        if (current?.path === targetPath) heroCover = c;
      })
      .catch(() => {});
  });

  // Sync Shuffle & Repeat modes to Windows SMTC
  $effect(() => {
    invoke("update_smtc_modes", { shuffle, repeat }).catch(() => {});
  });

  // Preload next track for gapless playback
  $effect(() => {
    const path = nextTrack?.path ?? null;
    void playing;
    invoke("set_next", { path }).catch(() => {});
  });

  $effect(() => {
    if (narrow && showLeft && showRight) showRight = false;
  });

  // Clear selection when switching between Library and Queue views
  let lastView: "home" | "room" | null = null;
  $effect(() => {
    const v = view;
    const before = lastView;
    lastView = v;
    if (before === null || before === v) return;
    selection = new Set();
    anchor = null;
    cursor = null;
    ctx = null;
  });

  function toggleLeft() {
    showLeft = !showLeft;
    if (showLeft && narrow) showRight = false;
  }

  function toggleRight(tab: "meta" | "lrc") {
    if (showRight && rightTab === tab) {
      showRight = false;
      return;
    }
    rightTab = tab;
    showRight = true;
    if (narrow) showLeft = false;
  }

  function toggleMute() {
    if (volume > 0) {
      prevVolume = volume;
      volume = 0;
    } else {
      volume = prevVolume > 0 ? prevVolume : 0.8;
    }
    flashVol();
  }

  function openPanel(which: "queue" | "meta" | "lrc") {
    if (view === "home") {
      view = "room";
      if (which === "queue") {
        showLeft = true;
        if (narrow) showRight = false;
      } else {
        rightTab = which;
        showRight = true;
        if (narrow) showLeft = false;
      }
    } else if (which === "queue") toggleLeft();
    else toggleRight(which);
  }

  async function focusFilter() {
    if (view !== "home") {
      view = "home";
      await tick();
    }
    filterEl?.focus();
    filterEl?.select();
  }

  function onKey(e: KeyboardEvent) {
    if (e.isComposing || e.keyCode === 229) return;

    if (showHelp) {
      if (e.key === "Escape" || e.key === "?" || e.key === "F1") {
        e.preventDefault();
        showHelp = false;
      }
      return;
    }

    if (ctx) {
      if (e.key === "Escape") {
        e.preventDefault();
        ctx = null;
      }
      return;
    }

    if (editor) {
      if (e.key === "Escape" && !editor.busy) {
        e.preventDefault();
        editor = null;
      }
      return;
    }

    const target = e.target;
    if (target instanceof HTMLInputElement && target.type === "text") {
      if (e.key === "Escape") {
        e.preventDefault();
        if (target === filterEl && search) search = "";
        else {
          addMenuOpen = false;
          target.blur();
        }
      }
      return;
    }

    if (
      e.key === "F1" ||
      (e.key === "?" && !(target instanceof HTMLInputElement))
    ) {
      e.preventDefault();
      showHelp = true;
      return;
    }

    if (e.key === "F2") {
      e.preventDefault();
      const items = selectedItems();
      if (items.length) openEditor(items);
      return;
    }

    if (e.key === "Escape") {
      e.preventDefault();
      if (addMenuOpen) addMenuOpen = false;
      else if (selection.size > 1) selection = new Set();
      else if (browseGroup !== null) browseGroup = null;
      else if (view === "room") view = "home";
      return;
    }

    const mod = e.ctrlKey || e.metaKey;
    if (mod && !e.shiftKey && !e.altKey) {
      const k = e.key.toLowerCase();
      if (k === "b") {
        e.preventDefault();
        openPanel("queue");
      } else if (k === "i") {
        e.preventDefault();
        openPanel("meta");
      } else if (k === "l") {
        e.preventDefault();
        openPanel("lrc");
      } else if (k === "f") {
        e.preventDefault();
        focusFilter();
      } else if (k === "z" && toast?.undo) {
        e.preventDefault();
        toast.undo();
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        next();
      } else if (e.key === "ArrowLeft") {
        e.preventDefault();
        prev();
      }
      return;
    }

    if (
      e.key === " " &&
      !(target instanceof HTMLInputElement && target.type === "checkbox")
    ) {
      e.preventDefault();
      if (e.repeat) return;
      if (e.shiftKey) stopPlayback();
      else toggle();
      return;
    }

    if (target instanceof HTMLInputElement || e.altKey || e.shiftKey) return;

    const k = e.key.toLowerCase();
    if (k === "s") toggleShuffle();
    else if (k === "r") cycleRepeat();
    else if (k === "m") toggleMute();
    else if (k === "t") showRemaining = !showRemaining;
    else if (e.key === "/") focusFilter();
    else if (e.key === "ArrowRight" && target !== trackEl) seekTo(elapsed + 5);
    else if (e.key === "ArrowLeft" && target !== trackEl) seekTo(elapsed - 5);
    else return;
    e.preventDefault();
  }

  function onKeyUp(e: KeyboardEvent) {
    if (e.key !== " ") return;
    if (e.target instanceof HTMLInputElement && e.target.type !== "range")
      return;
    e.preventDefault();
  }

  function flashVol() {
    volFlash = true;
    clearTimeout(volTimer);
    volTimer = setTimeout(() => (volFlash = false), 900);
  }

  function notify(msg: string, undo?: () => void) {
    clearTimeout(toastTimer);
    toast = { msg, undo };
    toastTimer = setTimeout(
      () => {
        toast = null;
        if (!library.length && !queue.length) {
          thumbs = {};
          thumbLru.length = 0;
          pendingThumbs.clear();
          heroCover = null;
          heroCoverPath = "";
        }
      },
      undo ? 7000 : 3500,
    );
  }

  function dropUndo() {
    if (toast?.undo) {
      clearTimeout(toastTimer);
      toast = null;
    }
  }

  function touchThumbLru(key: string) {
    const idx = thumbLru.indexOf(key);
    if (idx >= 0) thumbLru.splice(idx, 1);
    thumbLru.push(key);
    const keepKey = current ? coverKey(current) : null;
    while (thumbLru.length > MAX_THUMBS) {
      const oldest = thumbLru.shift();
      if (!oldest) break;
      if (oldest === keepKey) {
        thumbLru.push(oldest);
        if (thumbLru.length <= MAX_THUMBS + 1) break;
        continue;
      }
      delete thumbs[oldest];
    }
  }

  async function ensureThumb(t: Meta, force = false) {
    const key = coverKey(t);
    if (!force && key in thumbs) {
      touchThumbLru(key);
      return;
    }
    if (pendingThumbs.has(key)) return;
    pendingThumbs.add(key);
    try {
      thumbs[key] = await invoke<string | null>("get_thumb", { path: t.path });
      touchThumbLru(key);
    } catch {
      thumbs[key] = null;
    } finally {
      pendingThumbs.delete(key);
    }
  }

  // Favorites & Playlists actions
  function toggleFavorite(items: Item[]) {
    if (!items.length) return;
    const allIn = items.every((t) => favorites.has(t.path));
    const next = new Set(favorites);
    for (const t of items) {
      if (allIn) next.delete(t.path);
      else next.add(t.path);
    }
    favorites = next;
    notify(
      allIn
        ? items.length === 1
          ? `Removed “${items[0].title}” from Favorites`
          : `Removed ${items.length} songs from Favorites`
        : items.length === 1
          ? `Added “${items[0].title}” to Favorites`
          : `Added ${items.length} songs to Favorites`,
    );
  }

  function createPlaylist(name: string): boolean {
    const clean = name.trim();
    if (!clean) return false;
    const existing = playlists.find(
      (p) => p.name.trim().toLowerCase() === clean.toLowerCase(),
    );
    if (existing) {
      notify(`A playlist named “${existing.name}” already exists`);
      return false;
    }
    const id = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
    playlists = [...playlists, { id, name: clean, paths: [] }];
    activeTab = `pl:${id}`;
    browseGroup = null;
    notify(`Created playlist “${clean}”`);
    return true;
  }

  function deletePlaylist(id: string) {
    const target = playlists.find((p) => p.id === id);
    if (!target) return;
    const snap = [...playlists];
    playlists = playlists.filter((p) => p.id !== id);
    if (activeTab === `pl:${id}`) activeTab = "all";
    notify(`Deleted playlist “${target.name}”`, () => {
      playlists = snap;
      toast = null;
      clearTimeout(toastTimer);
    });
  }

  function addToPlaylist(playlistId: string, items: Item[]) {
    const pl = playlists.find((p) => p.id === playlistId);
    if (!pl || !items.length) return;
    const have = new Set(pl.paths);
    const fresh = items.map((t) => t.path).filter((p) => !have.has(p));
    if (!fresh.length) {
      notify(`Already in “${pl.name}”`);
      return;
    }
    playlists = playlists.map((p) =>
      p.id === playlistId ? { ...p, paths: [...p.paths, ...fresh] } : p,
    );
    notify(
      `Added ${fresh.length} song${fresh.length === 1 ? "" : "s"} to “${pl.name}”`,
    );
  }

  // Smart state polling: only runs while playing (zero idle wakeups)
  let pollInFlight = false;
  async function pollState() {
    if (pollInFlight) return;
    pollInFlight = true;
    try {
      const s = await invoke<{
        pos: number;
        ended: boolean;
        failed: boolean;
        advanced: string | null;
      }>("get_state");
      if (!dragging && !seekTimer) elapsed = s.pos;
      if (s.failed) {
        notify(`Couldn’t play “${current?.title ?? "this song"}”`);
        playing = false;
        stopped = true;
        elapsed = 0;
      } else if (s.advanced) {
        handleGaplessAdvance(s.advanced);
      } else if (s.ended) {
        handleEnded();
      }
    } catch {
      // Ignore transient IPC errors
    } finally {
      pollInFlight = false;
    }
  }

  $effect(() => {
    if (!playing) return;
    const needsFastLyrics =
      !docHidden &&
      view === "room" &&
      showRight &&
      rightTab === "lrc" &&
      synced;
    const ms = docHidden ? 1000 : needsFastLyrics ? 200 : 450;
    pollState();
    const id = setInterval(pollState, ms);
    return () => clearInterval(id);
  });

  // Import & immediately play files opened via OS ("Open with GlassPlayer") or second instance
  async function openExternalPaths(paths: string[]) {
    if (!paths.length) return;
    loading = true;
    const audioPaths: string[] = [];
    const folderPaths: string[] = [];
    for (const p of paths) {
      if (AUDIO_RE.test(p)) audioPaths.push(p);
      else folderPaths.push(p);
    }
    const metas: Meta[] = [];
    try {
      if (audioPaths.length) {
        metas.push(
          ...(await invoke<Meta[]>("read_metas", { paths: audioPaths }).catch(
            () => [],
          )),
        );
      }
      for (const dir of folderPaths) {
        metas.push(
          ...(await invoke<Meta[]>("add_folder", { path: dir }).catch(
            () => [],
          )),
        );
      }
    } finally {
      loading = false;
      scanProgress = null;
    }
    if (!metas.length) return;
    addItems(metas);
    const firstPath = metas[0].path;
    const matched = library.find((t) => t.path === firstPath);
    if (matched) {
      playFromLibrary(matched.uid);
    }
  }

  // Startup hydration: library, collections, watched folders, session, CLI args, & native events
  onMount(() => {
    let disposed = false;
    const unlisteners: (() => void)[] = [];

    const trackListen = (p: Promise<() => void>) => {
      p.then((u) => {
        if (disposed) u();
        else unlisteners.push(u);
      }).catch(() => {});
    };

    docHidden = document.visibilityState === "hidden";
    const onVisibility = () => {
      docHidden = document.visibilityState === "hidden";
      if (!docHidden && playing) pollState();
    };
    document.addEventListener("visibilitychange", onVisibility);
    unlisteners.push(() =>
      document.removeEventListener("visibilitychange", onVisibility),
    );

    trackListen(
      listen<boolean>("window-visibility", (ev) => {
        docHidden = !ev.payload;
        if (!docHidden && playing) pollState();
      }),
    );

    (async () => {
      try {
        const [metas, col, folders, sess, startupFiles] = await Promise.all([
          invoke<Meta[]>("load_library").catch(() => [] as Meta[]),
          invoke<Collections>("load_collections").catch(
            () => ({ favorites: [], playlists: [] }) as Collections,
          ),
          invoke<string[]>("load_folders").catch(() => [] as string[]),
          invoke<Session>("load_session").catch(() => null),
          invoke<string[]>("take_startup_files").catch(() => [] as string[]),
        ]);
        if (disposed) return;

        if (metas.length) library = metas.map(wrap);
        // Drop stale watched folders from previous cleared/removed libraries
        const activeFolders = library.length
          ? folders.filter((f) =>
              library.some((t) => pathInFolder(t.path, f)),
            )
          : [];
        watchedFolders = activeFolders;
        if (activeFolders.length !== folders.length) {
          invoke("save_folders", { folders: activeFolders }).catch(() => {});
        }
        favorites = new Set(col.favorites);
        playlists = col.playlists;
        collectionsReady = true;

        // Restore previous session (queue, track, saved position, shuffle/repeat)
        if (sess && sess.queue_paths.length) {
          const byPath = new Map(library.map((t) => [t.path, t]));
          const restoredQueue = sess.queue_paths
            .map((p) => byPath.get(p))
            .filter((x): x is Item => Boolean(x));
          if (restoredQueue.length) {
            queue = restoredQueue;
            shuffle = sess.shuffle;
            if (["off", "all", "one"].includes(sess.repeat)) {
              repeat = sess.repeat;
            }
            const cur = sess.current_path
              ? restoredQueue.find((t) => t.path === sess.current_path)
              : restoredQueue[0];
            if (cur) {
              currentId = cur.uid;
              elapsed = Math.max(
                0,
                Math.min(cur.duration, Number.isFinite(sess.pos) ? sess.pos : 0),
              );
              restoredSeekPos = elapsed > 1 ? elapsed : null;
              loadExtras(cur);
            }
          }
        }

        libraryReady = true;

        if (startupFiles.length) {
          await openExternalPaths(startupFiles);
        }
      } finally {
        if (!disposed) {
          libraryReady = true;
          collectionsReady = true;
          scanProgress = null;
        }
      }
    })();

    trackListen(
      listen<string>("media-key", (ev) => {
        switch (ev.payload) {
          case "toggle":
            toggle();
            break;
          case "play":
            if (!playing) toggle();
            break;
          case "pause":
            if (playing) toggle();
            break;
          case "next":
            next();
            break;
          case "prev":
            prev();
            break;
          case "stop":
            stopPlayback();
            break;
        }
      }),
    );

    trackListen(
      listen<string>("tray-action", (ev) => {
        if (ev.payload === "toggle") toggle();
        else if (ev.payload === "next") next();
        else if (ev.payload === "prev") prev();
      }),
    );

    trackListen(
      listen<string[]>("open-files", (ev) => {
        openExternalPaths(ev.payload);
      }),
    );

    trackListen(
      listen<ScanProgress>("scan-progress", (ev) => {
        scanProgress = ev.payload.done < ev.payload.total ? ev.payload : null;
      }),
    );

    trackListen(
      listen<DownloadProgress>("download-progress", (ev) => {
        downloadProgress = ev.payload;
      }),
    );

    trackListen(
      listen<number>("media-seek-to", (ev) => seekTo(ev.payload)),
    );
    trackListen(
      listen<number>("media-seek-by", (ev) => seekTo(elapsed + ev.payload)),
    );
    trackListen(
      listen<boolean>("media-shuffle", (ev) => {
        if (ev.payload !== shuffle) toggleShuffle();
      }),
    );
    trackListen(
      listen<string>("media-repeat", (ev) => {
        if (
          ev.payload === "off" ||
          ev.payload === "all" ||
          ev.payload === "one"
        ) {
          repeat = ev.payload;
        }
      }),
    );

    trackListen(
      getCurrentWebview().onDragDropEvent(async (ev) => {
        if (ev.payload.type !== "drop") return;
        loading = true;
        const audioPaths: string[] = [];
        const folderPaths: string[] = [];
        for (const p of ev.payload.paths) {
          if (AUDIO_RE.test(p)) audioPaths.push(p);
          else folderPaths.push(p);
        }
        const metas: Meta[] = [];
        try {
          if (audioPaths.length) {
            metas.push(
              ...(await invoke<Meta[]>("read_metas", {
                paths: audioPaths,
              }).catch(() => [])),
            );
          }
          for (const dir of folderPaths) {
            metas.push(
              ...(await invoke<Meta[]>("add_folder", { path: dir }).catch(
                () => [],
              )),
            );
          }
          if (folderPaths.length) {
            watchedFolders = await invoke<string[]>("load_folders").catch(
              () => watchedFolders,
            );
          }
        } finally {
          loading = false;
          scanProgress = null;
        }
        addItems(metas);
      }),
    );

    return () => {
      disposed = true;
      for (const u of unlisteners) u();
    };
  });

  function syncSmtc(t: Item, posSecs?: number) {
    invoke("update_smtc_meta", {
      title: t.title,
      artist: t.artist,
      album: t.album,
      duration: t.duration,
      path: t.path,
      playing,
      position: posSecs ?? elapsed,
    }).catch(() => {});
  }

  function handleGaplessAdvance(path: string) {
    const nxt =
      nextTrack?.path === path
        ? nextTrack
        : queue.find((x) => x.path === path);
    if (!nxt) return;
    currentId = nxt.uid;
    elapsed = 0;
    restoredSeekPos = null;
    if (selection.size <= 1) {
      selection = new Set([nxt.uid]);
      anchor = nxt.uid;
      cursor = nxt.uid;
    }
    lyrics = [];
    synced = false;
    lyricsSource = null;
    stopped = false;
    playing = true;
    loadExtras(nxt);
    syncSmtc(nxt);
  }

  async function playItem(uid: number, startPos = 0) {
    const t = queue.find((x) => x.uid === uid);
    if (!t) return;
    currentId = uid;
    if (selection.size <= 1) {
      selection = new Set([uid]);
      anchor = uid;
      cursor = uid;
    }
    elapsed = startPos;
    restoredSeekPos = null;
    lyrics = [];
    synced = false;
    lyricsSource = null;
    stopped = false;
    try {
      await invoke("play", { path: t.path });
      playing = true;
      if (startPos > 0) {
        invoke("seek", { seconds: startPos, playing: true }).catch(() => {});
      }
      loadExtras(t);
      syncSmtc(t);
    } catch {
      playing = false;
      stopped = true;
      notify(`Couldn’t play “${t.title}”`);
    }
  }

  function playAt(i: number) {
    if (i >= 0 && i < queue.length) return playItem(queue[i].uid);
  }

  function playList(items: Item[], startUid: number) {
    const start = items.find((t) => t.uid === startUid) ?? items[0];
    if (!start) return;
    dropUndo();
    if (shuffle) {
      originalQueue = [...items];
      queue = [
        start,
        ...shuffleArray(items.filter((t) => t.uid !== start.uid)),
      ];
    } else {
      originalQueue = [];
      queue = [...items];
    }
    return playItem(start.uid);
  }

  const playFromLibrary = (uid: number) => playList(filteredLibrary, uid);

  function playSelection() {
    const sel = filteredLibrary.filter((t) => selection.has(t.uid));
    if (sel.length === 1) return playFromLibrary(sel[0].uid);
    if (sel.length) return playList(sel, sel[0].uid);
  }

  function addToQueue(items: Item[]) {
    const inQueue = new Set(queue.map((t) => t.uid));
    const fresh = items.filter((t) => !inQueue.has(t.uid));
    if (!fresh.length) {
      notify("Already in the queue");
      return;
    }
    if (shuffle) {
      originalQueue = [...originalQueue, ...fresh];
      queue = [...queue, ...shuffleArray(fresh)];
    } else {
      queue = [...queue, ...fresh];
    }
    notify(
      `Added ${fresh.length} song${fresh.length === 1 ? "" : "s"} to the queue`,
    );
  }

  function playAfterCurrent(items: Item[]) {
    if (!items.length) return;
    const curPath = current?.path ?? null;
    const seen = new Set<string>();
    const toPlace: Item[] = [];
    for (const t of items) {
      if (t.path === curPath || seen.has(t.path)) continue;
      seen.add(t.path);
      toPlace.push(t);
    }
    if (!toPlace.length) {
      notify("Already playing this song");
      return;
    }

    dropUndo();
    const movePaths = new Set(toPlace.map((t) => t.path));
    const existingByPath = new Map(queue.map((t) => [t.path, t]));
    const resolved = toPlace.map((t) => existingByPath.get(t.path) ?? t);

    const remaining = queue.filter((t) => !movePaths.has(t.path));
    const curIdx =
      currentId !== null ? remaining.findIndex((t) => t.uid === currentId) : -1;
    const insertAt = curIdx >= 0 ? curIdx + 1 : 0;

    remaining.splice(insertAt, 0, ...resolved);
    queue = remaining;

    if (shuffle && originalQueue.length) {
      const remOrig = originalQueue.filter((t) => !movePaths.has(t.path));
      const origCurIdx =
        currentId !== null
          ? remOrig.findIndex((t) => t.uid === currentId)
          : -1;
      const origInsertAt = origCurIdx >= 0 ? origCurIdx + 1 : 0;
      remOrig.splice(origInsertAt, 0, ...resolved);
      originalQueue = remOrig;
    }

    notify(
      resolved.length === 1
        ? `Playing “${resolved[0].title}” next`
        : `Playing ${resolved.length} songs next`,
    );
  }

  const targets = (t: Item) =>
    selection.has(t.uid) ? new Set(selection) : new Set([t.uid]);

  const targetItems = (t: Item) => {
    const ids = targets(t);
    return library.filter((x) => ids.has(x.uid));
  };

  function selectedItems() {
    const ids =
      selection.size > 0
        ? [...selection]
        : cursor !== null
          ? [cursor]
          : [];
    const byUid = new Map<number, Item>();
    for (const t of library) byUid.set(t.uid, t);
    for (const t of queue) if (!byUid.has(t.uid)) byUid.set(t.uid, t);
    const out: Item[] = [];
    for (const id of ids) {
      const item = byUid.get(id);
      if (item) out.push(item);
    }
    return out;
  }

  function openContext(e: MouseEvent, t: Item, scope: "library" | "queue") {
    e.preventDefault();
    if (!selection.has(t.uid)) {
      selection = new Set([t.uid]);
      anchor = t.uid;
    }
    cursor = t.uid;
    ensureThumb(t);
    const w = 244;
    const h = Math.min(window.innerHeight - 16, 300 + playlists.length * 36);
    ctx = {
      x: Math.max(8, Math.min(e.clientX, window.innerWidth - w - 8)),
      y: Math.max(8, Math.min(e.clientY, window.innerHeight - h - 8)),
      scope,
    };
  }

  async function openEditor(items: Item[]) {
    if (!items.length) return;
    const one = items.length === 1 ? items[0] : null;
    const preview = one ? (thumbs[coverKey(one)] ?? null) : null;
    editor = {
      items,
      busy: false,
      error: "",
      coverPreview: preview,
      coverPath: null,
      removeCover: false,
      form: {
        title: one?.title ?? "",
        artist: one && one.artist !== "Unknown artist" ? one.artist : "",
        album: one && one.album !== "Unknown album" ? one.album : "",
        year: one?.year ? String(one.year) : "",
        genre: one?.genre ?? "",
        track: one?.track ? String(one.track) : "",
      },
    };
    if (one && !preview) {
      invoke<string | null>("get_thumb", { path: one.path })
        .then((t) => {
          if (editor && editor.items[0]?.uid === one.uid && !editor.removeCover) {
            editor.coverPreview = t;
          }
        })
        .catch(() => {});
    }
    await tick();
    document.getElementById("edit-first")?.focus();
  }

  async function saveEditor() {
    const ed = editor;
    if (!ed || ed.busy) return;
    const f = ed.form;
    const single = ed.items.length === 1;
    if (single && !f.title.trim()) {
      ed.error = "The title can’t be empty.";
      return;
    }
    const edit: Record<string, string | boolean> = {};
    const put = (k: string, v: string) => {
      if (single || v.trim() !== "") edit[k] = v;
    };
    if (single) {
      edit.title = f.title;
      edit.track = f.track;
    }
    put("artist", f.artist);
    put("album", f.album);
    put("year", f.year);
    put("genre", f.genre);
    if (ed.coverPath) edit.cover_path = ed.coverPath;
    if (ed.removeCover) edit.remove_cover = true;

    const artChanged = Boolean(ed.coverPath || ed.removeCover);
    const prevBrowse = browseGroup;
    ed.busy = true;
    ed.error = "";
    try {
      const updated = await invoke<Meta[]>("write_meta", {
        paths: ed.items.map((t) => t.path),
        edit,
      });

      const byPath = new Map(updated.map((m) => [m.path, m]));
      const applyBatch = (arr: Item[]) =>
        arr.map((t) => {
          const fresh = byPath.get(t.path);
          return fresh ? { ...t, ...fresh, uid: t.uid } : t;
        });
      library = applyBatch(library);
      queue = applyBatch(queue);
      if (originalQueue.length) originalQueue = applyBatch(originalQueue);

      // Keep active Album/Artist drill-down in sync if the group was renamed
      if (prevBrowse !== null && updated.length > 0) {
        if (
          activeTab === "albums" &&
          !library.some((t) => t.album === prevBrowse)
        ) {
          browseGroup = updated[0].album;
        } else if (
          activeTab === "artists" &&
          !library.some((t) => t.artist === prevBrowse)
        ) {
          browseGroup = updated[0].artist;
        }
      }

      // Invalidate old & new thumbnail keys cleanly so list rows re-render immediately
      const nextThumbs = { ...thumbs };
      updated.forEach((m, i) => {
        const oldKey = coverKey(ed.items[i]);
        const newKey = coverKey(m);
        if (artChanged || oldKey !== newKey) {
          delete nextThumbs[oldKey];
          delete nextThumbs[newKey];
        }
      });
      thumbs = nextThumbs;
      updated.forEach((m) => {
        ensureThumb(m, true);
      });

      if (current) {
        const curUpdated = byPath.get(current.path);
        if (curUpdated && artChanged) {
          heroCoverPath = "";
          invoke<string | null>("get_cover", { path: current.path })
            .then((c) => {
              heroCover = c;
              heroCoverPath = current?.path ?? "";
            })
            .catch(() => {});
        }
        syncSmtc(current);
      }
      editor = null;
      notify(
        updated.length === 1
          ? "Saved to the file"
          : `Saved ${updated.length} songs`,
      );
    } catch (err) {
      ed.busy = false;
      ed.error = typeof err === "string" ? err : "Couldn’t write the tags";
    }
  }

  async function toggle() {
    if (!current) {
      if (view === "room" && queue.length) {
        const keep = cursor !== null && queue.some((t) => t.uid === cursor);
        return playItem(keep ? (cursor as number) : queue[0].uid);
      }
      const start =
        (cursor !== null
          ? filteredLibrary.find((t) => t.uid === cursor)
          : undefined) ??
        filteredLibrary[0] ??
        library[0];
      if (start) return playFromLibrary(start.uid);
      view = "home";
      addMenuOpen = true;
      return;
    }
    if (stopped) {
      return playItem(current.uid, restoredSeekPos ?? 0);
    }
    await invoke(playing ? "pause" : "resume").catch(() => {});
    playing = !playing;
  }

  async function stopPlayback() {
    if (!current && stopped) return;
    await invoke("stop").catch(() => {});
    playing = false;
    stopped = true;
    elapsed = 0;
    restoredSeekPos = null;
  }

  function shuffleArray(arr: Item[]) {
    const copy = [...arr];
    for (let i = copy.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [copy[i], copy[j]] = [copy[j], copy[i]];
    }
    return copy;
  }

  function toggleShuffle() {
    shuffle = !shuffle;
    dropUndo();
    if (!queue.length) return;
    if (shuffle) {
      originalQueue = [...queue];
      const cur = current;
      const rest = queue.filter((t) => t.uid !== cur?.uid);
      queue = cur ? [cur, ...shuffleArray(rest)] : shuffleArray(queue);
    } else if (originalQueue.length) {
      queue = [...originalQueue];
      originalQueue = [];
    }
  }

  function handleEnded() {
    if (!queue.length) return;
    if (repeat === "one") {
      playAt(index >= 0 ? index : 0);
    } else if (index + 1 < queue.length) {
      playAt(index + 1);
    } else if (repeat === "all") {
      playAt(0);
    } else {
      stopPlayback();
    }
  }

  function next() {
    if (!queue.length) return;
    if (index + 1 < queue.length) {
      playAt(index + 1);
    } else if (repeat !== "off") {
      playAt(0);
    } else {
      stopPlayback();
    }
  }

  function prev() {
    if (!queue.length) return;
    if (elapsed > 3 || (index <= 0 && repeat === "off")) {
      return seekTo(0);
    }
    if (index > 0) {
      playAt(index - 1);
    } else if (repeat !== "off") {
      playAt(queue.length - 1);
    }
  }

  function cycleRepeat() {
    repeat = repeat === "off" ? "all" : repeat === "all" ? "one" : "off";
  }

  $effect(() => {
    invoke("set_volume", { volume }).catch(() => {});
  });

  let seekTimer: ReturnType<typeof setTimeout> | undefined;

  function seekTo(t: number) {
    if (!current || !Number.isFinite(t)) return;
    elapsed = Math.max(0, Math.min(current.duration, t));
    if (stopped) {
      restoredSeekPos = elapsed;
      return;
    }
    clearTimeout(seekTimer);
    seekTimer = setTimeout(() => {
      seekTimer = undefined;
      invoke("seek", { seconds: elapsed, playing }).catch(() => {});
    }, 40);
  }

  function posFromEvent(e: PointerEvent) {
    if (!trackEl) return 0;
    const r = trackEl.getBoundingClientRect();
    if (r.width <= 0) return 0;
    const ratio = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    return ratio * (current?.duration ?? 0);
  }
  function seekDown(e: PointerEvent) {
    if (!current || !trackEl) return;
    dragging = true;
    dragPos = posFromEvent(e);
    trackEl.setPointerCapture(e.pointerId);
  }
  function seekMove(e: PointerEvent) {
    const t = posFromEvent(e);
    hoverPos = t;
    if (dragging) dragPos = t;
  }
  function seekLeave() {
    hoverPos = null;
  }
  function seekUp() {
    if (!dragging) return;
    dragging = false;
    seekTo(dragPos);
  }
  function seekKey(e: KeyboardEvent) {
    if (e.key === "ArrowRight") {
      e.stopPropagation();
      seekTo(elapsed + 5);
    }
    if (e.key === "ArrowLeft") {
      e.stopPropagation();
      seekTo(elapsed - 5);
    }
  }

  const visible = () => (view === "home" ? filteredLibrary : queue);

  function selectRange(toUid: number, additive: boolean) {
    const list = visible();
    const to = list.findIndex((x) => x.uid === toUid);
    if (to < 0) return;
    const a = anchor === null ? -1 : list.findIndex((x) => x.uid === anchor);
    const from = a < 0 ? to : a;
    const [lo, hi] = from < to ? [from, to] : [to, from];
    const ids = list.slice(lo, hi + 1).map((x) => x.uid);
    selection = new Set(additive ? [...selection, ...ids] : ids);
  }

  function rowClick(e: MouseEvent, t: Item) {
    const additive = e.ctrlKey || e.metaKey;
    if (e.shiftKey) {
      selectRange(t.uid, additive);
    } else if (additive) {
      const s = new Set(selection);
      if (!s.delete(t.uid)) s.add(t.uid);
      selection = s;
      anchor = t.uid;
    } else {
      selection = new Set([t.uid]);
      anchor = t.uid;
    }
    cursor = t.uid;
    ensureThumb(t);
  }

  function listKey(e: KeyboardEvent) {
    if (e.isComposing || e.keyCode === 229) return;
    if (showHelp || e.target instanceof HTMLButtonElement) return;
    const list = visible();
    const i = cursor === null ? -1 : list.findIndex((t) => t.uid === cursor);
    const key = e.key;
    if (key === "ArrowDown" || key === "ArrowUp") {
      e.preventDefault();
      const dir = key === "ArrowDown" ? 1 : -1;
      if (e.altKey) {
        if (view === "room" && selection.size) {
          moveItems(new Set(selection), dir);
          return;
        }
        if (
          view === "home" &&
          activePlaylistId &&
          !search.trim() &&
          sortKey === "added" &&
          selection.size
        ) {
          movePlaylistItems(new Set(selection), dir);
          return;
        }
      }
      const ni = Math.max(0, Math.min(list.length - 1, i + dir));
      const t = list[ni];
      if (!t) return;
      if (e.shiftKey) selectRange(t.uid, false);
      else {
        selection = new Set([t.uid]);
        anchor = t.uid;
      }
      cursor = t.uid;
      ensureThumb(t);
      revealRow(t.uid);
    } else if (key === "Enter" && cursor !== null) {
      if (view === "home") playFromLibrary(cursor);
      else playItem(cursor);
    } else if ((key === "Delete" || key === "Backspace") && selection.size) {
      e.preventDefault();
      if (view === "home") removeFromSection(new Set(selection));
      else removeUids(new Set(selection), "queue");
    } else if ((e.ctrlKey || e.metaKey) && key.toLowerCase() === "a") {
      e.preventDefault();
      selection = new Set(list.map((t) => t.uid));
    }
  }

  async function revealRow(uid: number | null, center = false) {
    if (uid === null) return;
    await tick();
    if (view === "home") {
      const ul = homeListEl;
      if (!ul) return;
      const idx = filteredLibrary.findIndex((t) => t.uid === uid);
      if (idx < 0) return;
      const top = idx * LIB_ROW_STRIDE;
      const bottom = top + LIB_ROW_STRIDE;
      if (center) ul.scrollTop = Math.max(0, top - ul.clientHeight / 2 + 28);
      else if (top < ul.scrollTop) ul.scrollTop = top;
      else if (bottom > ul.scrollTop + ul.clientHeight)
        ul.scrollTop = bottom - ul.clientHeight;
      return;
    }
    const ul = queueListEl;
    const el = ul?.querySelector<HTMLElement>(`[data-uid="${uid}"]`);
    if (!ul || !el) return;
    const top = el.offsetTop;
    const bottom = top + el.offsetHeight;
    if (center) ul.scrollTop = top - ul.clientHeight / 2 + el.offsetHeight / 2;
    else if (top < ul.scrollTop) ul.scrollTop = top;
    else if (bottom > ul.scrollTop + ul.clientHeight)
      ul.scrollTop = bottom - ul.clientHeight;
  }

  function revealCurrent() {
    if (currentId !== null) revealRow(currentId, true);
  }

  function moveItems(uids: Set<number>, dir: -1 | 1) {
    if (!uids.size) return;
    dropUndo();
    const arr = [...queue];
    if (dir === -1) {
      for (let i = 1; i < arr.length; i++)
        if (uids.has(arr[i].uid) && !uids.has(arr[i - 1].uid))
          [arr[i - 1], arr[i]] = [arr[i], arr[i - 1]];
    } else {
      for (let i = arr.length - 2; i >= 0; i--)
        if (uids.has(arr[i].uid) && !uids.has(arr[i + 1].uid))
          [arr[i], arr[i + 1]] = [arr[i + 1], arr[i]];
    }
    queue = arr;
    revealRow(cursor);
  }

  function reorderTo(uids: Set<number>, targetIndex: number) {
    if (!uids.size) return;
    dropUndo();
    const moving = queue.filter((t) => uids.has(t.uid));
    if (!moving.length) return;
    let adjusted = targetIndex;
    for (let i = 0; i < targetIndex && i < queue.length; i++) {
      if (uids.has(queue[i].uid)) adjusted -= 1;
    }
    const remaining = queue.filter((t) => !uids.has(t.uid));
    const clamped = Math.max(0, Math.min(remaining.length, adjusted));
    remaining.splice(clamped, 0, ...moving);
    queue = remaining;
  }

  function movePlaylistItems(uids: Set<number>, dir: -1 | 1) {
    if (!activePlaylistId || !uids.size) return;
    const pl = playlists.find((p) => p.id === activePlaylistId);
    if (!pl) return;
    const byPath = new Map(library.map((t) => [t.path, t]));
    const visiblePaths = pl.paths.filter((p) => byPath.has(p));
    const missingPaths = pl.paths.filter((p) => !byPath.has(p));
    const isSel = (p: string) => {
      const item = byPath.get(p);
      return item ? uids.has(item.uid) : false;
    };
    const arr = [...visiblePaths];
    if (dir === -1) {
      for (let i = 1; i < arr.length; i++) {
        if (isSel(arr[i]) && !isSel(arr[i - 1])) {
          [arr[i - 1], arr[i]] = [arr[i], arr[i - 1]];
        }
      }
    } else {
      for (let i = arr.length - 2; i >= 0; i--) {
        if (isSel(arr[i]) && !isSel(arr[i + 1])) {
          [arr[i], arr[i + 1]] = [arr[i + 1], arr[i]];
        }
      }
    }
    playlists = playlists.map((p) =>
      p.id === activePlaylistId
        ? { ...p, paths: [...arr, ...missingPaths] }
        : p,
    );
    revealRow(cursor);
  }

  function reorderPlaylist(uids: Set<number>, targetIndex: number) {
    if (!activePlaylistId || !uids.size) return;
    const pl = playlists.find((p) => p.id === activePlaylistId);
    if (!pl) return;
    const byPath = new Map(library.map((t) => [t.path, t]));
    const visiblePaths = pl.paths.filter((p) => byPath.has(p));
    const missingPaths = pl.paths.filter((p) => !byPath.has(p));
    const movingPaths = visiblePaths.filter((p) => {
      const item = byPath.get(p);
      return item ? uids.has(item.uid) : false;
    });
    if (!movingPaths.length) return;
    const movingSet = new Set(movingPaths);
    let adjusted = targetIndex;
    for (let i = 0; i < Math.min(targetIndex, visiblePaths.length); i++) {
      if (movingSet.has(visiblePaths[i])) adjusted -= 1;
    }
    const remaining = visiblePaths.filter((p) => !movingSet.has(p));
    const clamped = Math.max(0, Math.min(remaining.length, adjusted));
    remaining.splice(clamped, 0, ...movingPaths);
    playlists = playlists.map((p) =>
      p.id === activePlaylistId
        ? { ...p, paths: [...remaining, ...missingPaths] }
        : p,
    );
  }

  function normFolderPrefix(f: string): string {
    return f.trim().toLowerCase().replace(/[\\/]+$/, "");
  }

  function pathInFolder(filePath: string, folder: string): boolean {
    const pre = normFolderPrefix(folder);
    if (!pre) return false;
    const low = filePath.toLowerCase();
    return low.startsWith(`${pre}\\`) || low.startsWith(`${pre}/`);
  }

  function persistFolders(next: string[]) {
    watchedFolders = next;
    invoke("save_folders", { folders: next }).catch(() => {});
  }

  function pruneUnusedWatchedFolders(items: Item[]) {
    if (!watchedFolders.length) return;
    const kept = items.length
      ? watchedFolders.filter((f) => items.some((t) => pathInFolder(t.path, f)))
      : [];
    if (kept.length !== watchedFolders.length) {
      persistFolders(kept);
    }
  }

  function removeWatchedFolder(folder: string) {
    const snap = [...watchedFolders];
    const next = watchedFolders.filter((f) => f !== folder);
    if (next.length === watchedFolders.length) return;
    persistFolders(next);
    const name = folder.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || folder;
    notify(`Removed “${name}” from scan history`, () => {
      persistFolders(snap);
      toast = null;
      clearTimeout(toastTimer);
    });
  }

  function clearWatchedFolders() {
    if (!watchedFolders.length) return;
    const n = watchedFolders.length;
    const snap = [...watchedFolders];
    persistFolders([]);
    notify(
      `Erased scan history (${n} folder${n === 1 ? "" : "s"})`,
      () => {
        persistFolders(snap);
        toast = null;
        clearTimeout(toastTimer);
      },
    );
  }

  async function removeUids(
    uids: Set<number>,
    scope: "queue" | "library" = "queue",
    label?: string,
  ) {
    if (!uids.size) return;
    const inQueue = queue.some((t) => uids.has(t.uid));
    if (scope === "queue" && !inQueue) return;
    const snap: Snapshot = {
      queue: [...queue],
      original: [...originalQueue],
      library: [...library],
      currentId,
    };
    const foldersSnap = [...watchedFolders];
    const first = (scope === "library" ? library : queue).find((t) =>
      uids.has(t.uid),
    );
    const firstIdx = queue.findIndex((t) => uids.has(t.uid));
    const removingCurrent = currentId !== null && uids.has(currentId);
    const wasPlaying = playing;
    const successor = removingCurrent
      ? queue.slice(index + 1).find((t) => !uids.has(t.uid))
      : undefined;

    if (inQueue) {
      queue = queue.filter((t) => !uids.has(t.uid));
      originalQueue = originalQueue.filter((t) => !uids.has(t.uid));
    }
    if (scope === "library") {
      library = library.filter((t) => !uids.has(t.uid));
      pruneUnusedWatchedFolders(library);
    }

    const rest = new Set([...selection].filter((id) => !uids.has(id)));
    if (scope === "queue") {
      const neighbour = queue[Math.min(firstIdx, queue.length - 1)];
      if (!rest.size && neighbour) rest.add(neighbour.uid);
      if (cursor === null || uids.has(cursor)) cursor = neighbour?.uid ?? null;
    } else if (cursor !== null && uids.has(cursor)) {
      cursor = null;
    }
    selection = rest;
    anchor = cursor;

    if (removingCurrent) {
      if (wasPlaying && successor) {
        await playItem(successor.uid);
      } else {
        await invoke("stop").catch(() => {});
        currentId = null;
        playing = false;
        stopped = true;
        elapsed = 0;
        restoredSeekPos = null;
        lyrics = [];
        synced = false;
        lyricsSource = null;
      }
    }

    const n = uids.size;
    const from = scope === "library" ? "library" : "queue";
    notify(
      label ??
        (n === 1 && first
          ? `Removed “${first.title}” from the ${from}`
          : `Removed ${n} songs from the ${from}`),
      () => {
        queue = snap.queue;
        originalQueue = snap.original;
        library = snap.library;
        if (scope === "library") persistFolders(foldersSnap);
        if (currentId === null && snap.currentId !== null) {
          currentId = snap.currentId;
        }
        toast = null;
        clearTimeout(toastTimer);
      },
    );
  }

  function clearQueue() {
    const n = queue.length;
    removeUids(
      new Set(queue.map((t) => t.uid)),
      "queue",
      `Cleared the queue (${n} song${n === 1 ? "" : "s"}). The library is untouched`,
    );
  }

  function removeFromSection(uids: Set<number>) {
    if (!uids.size) return;
    const items = library.filter((t) => uids.has(t.uid));
    if (!items.length) return;

    if (activeTab === "favorites") {
      const snap = new Set(favorites);
      const next = new Set(favorites);
      for (const t of items) next.delete(t.path);
      favorites = next;
      selection = new Set([...selection].filter((id) => !uids.has(id)));
      if (cursor !== null && uids.has(cursor)) cursor = null;
      notify(
        items.length === 1
          ? `Removed “${items[0].title}” from Favorites`
          : `Removed ${items.length} songs from Favorites`,
        () => {
          favorites = snap;
          toast = null;
          clearTimeout(toastTimer);
        },
      );
      return;
    }

    if (activePlaylistId) {
      const pl = playlists.find((p) => p.id === activePlaylistId);
      if (!pl) return;
      const snap = playlists.map((p) => ({ ...p, paths: [...p.paths] }));
      const drop = new Set(items.map((t) => t.path));
      playlists = playlists.map((p) =>
        p.id === activePlaylistId
          ? { ...p, paths: p.paths.filter((x) => !drop.has(x)) }
          : p,
      );
      selection = new Set([...selection].filter((id) => !uids.has(id)));
      if (cursor !== null && uids.has(cursor)) cursor = null;
      notify(
        items.length === 1
          ? `Removed “${items[0].title}” from “${pl.name}”`
          : `Removed ${items.length} songs from “${pl.name}”`,
        () => {
          playlists = snap;
          toast = null;
          clearTimeout(toastTimer);
        },
      );
      return;
    }

    removeUids(uids, "library");
  }

  function clearCurrentSection() {
    if (activeTab === "favorites") {
      const n = favorites.size;
      if (!n) return;
      const snap = new Set(favorites);
      favorites = new Set();
      selection = new Set();
      cursor = null;
      notify(`Cleared Favorites (${n} song${n === 1 ? "" : "s"})`, () => {
        favorites = snap;
        toast = null;
        clearTimeout(toastTimer);
      });
      return;
    }
    if (activePlaylistId) {
      const pl = playlists.find((p) => p.id === activePlaylistId);
      if (!pl || !pl.paths.length) return;
      const n = pl.paths.length;
      const snap = playlists.map((p) => ({ ...p, paths: [...p.paths] }));
      playlists = playlists.map((p) =>
        p.id === activePlaylistId ? { ...p, paths: [] } : p,
      );
      selection = new Set();
      cursor = null;
      notify(`Cleared “${pl.name}” (${n} song${n === 1 ? "" : "s"})`, () => {
        playlists = snap;
        toast = null;
        clearTimeout(toastTimer);
      });
      return;
    }
    clearLibrary();
  }

  function clearLibrary() {
    const n = library.length;
    removeUids(
      new Set(library.map((t) => t.uid)),
      "library",
      `Cleared the library (${n} song${n === 1 ? "" : "s"})`,
    );
  }

  function addItems(metas: Meta[], note?: string) {
    const have = new Set(library.map((t) => t.path));
    const fresh = metas.filter((m) => !have.has(m.path)).map(wrap);
    const skipped = metas.length - fresh.length;
    if (fresh.length) library = [...library, ...fresh];
    const parts = [
      fresh.length
        ? `Added ${fresh.length} song${fresh.length === 1 ? "" : "s"} to the library`
        : "Nothing new to add",
    ];
    if (skipped) parts.push(`${skipped} already in the library`);
    if (note) parts.push(note);
    notify(parts.join(" · "));
  }

  async function addFiles() {
    const picked = await open({
      multiple: true,
      filters: [
        {
          name: "Audio",
          extensions: [...AUDIO_EXTS],
        },
      ],
    });
    if (!picked) return;
    const paths = Array.isArray(picked) ? picked : [picked];
    loading = true;
    let metas: Meta[] = [];
    try {
      metas = await invoke<Meta[]>("read_metas", { paths });
    } catch {
      metas = [];
    } finally {
      loading = false;
      scanProgress = null;
    }
    addItems(metas);
  }

  async function addFolder() {
    const dir = await open({ directory: true });
    if (typeof dir !== "string") return;
    loading = true;
    let found: Meta[] = [];
    try {
      found = await invoke<Meta[]>("add_folder", { path: dir });
      watchedFolders = await invoke<string[]>("load_folders").catch(
        () => watchedFolders,
      );
    } catch {
      found = [];
    } finally {
      loading = false;
      scanProgress = null;
    }
    addItems(found);
  }

  async function rescanFolders() {
    if (loading) return;
    loading = true;
    try {
      const res = await invoke<{ songs: Meta[]; folders: string[] }>(
        "rescan_folders",
      );
      watchedFolders = res.folders;
      const scannedByPath = new Map(res.songs.map((m) => [m.path, m]));
      const existingPaths = new Set(library.map((t) => t.path));
      const fresh = res.songs
        .filter((m) => !existingPaths.has(m.path))
        .map(wrap);

      // Remove tracks belonging to watched folders that were deleted from disk,
      // and refresh metadata of existing tracks that may have changed on disk.
      const normalizedFolders = res.folders.map((f) =>
        f.toLowerCase().replace(/[\\/]+$/, ""),
      );
      const inWatched = (p: string) => {
        const low = p.toLowerCase();
        return normalizedFolders.some(
          (f) => low.startsWith(`${f}\\`) || low.startsWith(`${f}/`),
        );
      };
      let updatedCount = 0;
      const kept = library
        .filter((t) => !inWatched(t.path) || scannedByPath.has(t.path))
        .map((t) => {
          const m = scannedByPath.get(t.path);
          if (!m) return t;
          if (
            m.title !== t.title ||
            m.artist !== t.artist ||
            m.album !== t.album ||
            m.year !== t.year ||
            m.genre !== t.genre ||
            m.track !== t.track
          ) {
            updatedCount += 1;
            return { ...t, ...m, uid: t.uid };
          }
          return t;
        });
      const removedCount = library.length - kept.length;
      if (fresh.length || removedCount > 0 || updatedCount > 0) {
        library = [...kept, ...fresh];
        if (updatedCount > 0) {
          queue = queue.map((t) => {
            const m = scannedByPath.get(t.path);
            return m ? { ...t, ...m, uid: t.uid } : t;
          });
        }
      }
      const parts: string[] = [];
      if (fresh.length)
        parts.push(`+${fresh.length} new song${fresh.length === 1 ? "" : "s"}`);
      if (updatedCount)
        parts.push(`${updatedCount} updated`);
      if (removedCount) parts.push(`-${removedCount} missing removed`);
      notify(parts.length ? `Rescan: ${parts.join(", ")}` : "Library is up to date");
    } catch {
      notify("Couldn’t rescan watched folders");
    } finally {
      loading = false;
      scanProgress = null;
    }
  }

  async function downloadFromYt() {
    const q = ytInput.trim();
    if (!q || downloading) return;
    downloading = true;
    downloadProgress = { percent: null, stage: "Starting yt-dlp…" };
    addMenuOpen = false;
    try {
      const res = await invoke<{ songs: Meta[]; lyrics_note: string | null }>(
        "download_url",
        { urlOrQuery: q, embedInFile: embedLyricsPref, format: ytFormat },
      );
      ytInput = "";
      addItems(
        res.songs,
        res.lyrics_note ? `lyrics: ${res.lyrics_note}` : undefined,
      );
    } catch (err) {
      notify(typeof err === "string" ? err : "Download failed");
    } finally {
      downloading = false;
      downloadProgress = null;
    }
  }

  function cancelDownload() {
    invoke("cancel_download").catch(() => {});
  }

  function applyLyrics(raw: string | null) {
    lyricsRaw = raw ?? "";
    const parsed = parseLyricsText(raw);
    lyrics = parsed.lines;
    synced = parsed.synced;
  }

  async function copyLyrics() {
    if (!lyricsRaw.trim()) return;
    try {
      await navigator.clipboard.writeText(lyricsRaw);
      notify("Copied lyrics to clipboard");
    } catch {
      notify("Couldn’t copy lyrics to clipboard");
    }
  }

  async function exportLyrics() {
    const t = current;
    if (!t || !lyricsSource || lyricsBusy) return;
    const baseName = (
      t.artist && t.artist.toLowerCase() !== "unknown artist"
        ? `${t.artist} - ${t.title}`
        : t.title
    )
      .replace(/[<>:"/\\|?*]+/g, "_")
      .trim();
    const dest = await save({
      defaultPath: `${baseName || "lyrics"}.lrc`,
      filters: [
        { name: "LRC Lyrics", extensions: ["lrc"] },
        { name: "Plain Text", extensions: ["txt"] },
      ],
    });
    if (typeof dest !== "string" || !dest) return;
    lyricsBusy = true;
    try {
      await invoke("export_lyrics", { path: t.path, destPath: dest });
      notify("Extracted lyrics to file");
    } catch (err) {
      notify(typeof err === "string" ? err : "Couldn’t extract lyrics");
    } finally {
      lyricsBusy = false;
    }
  }

  async function reloadLyrics(t: Meta) {
    const info = await invoke<{
      text: string;
      source: "embedded" | "file";
    } | null>("get_lyrics", { path: t.path }).catch(() => null);
    if (current?.path === t.path) {
      lyricsSource = info?.source ?? null;
      applyLyrics(info?.text ?? null);
    }
  }

  async function loadExtras(t: Meta) {
    await Promise.all([ensureThumb(t), reloadLyrics(t)]);
  }

  function clearDelay(path: string) {
    const next = { ...lyricDelays };
    delete next[path];
    lyricDelays = next;
  }

  async function removeLyrics() {
    const t = current;
    const src = lyricsSource;
    if (!t || !src || lyricsBusy) return;
    lyricsBusy = true;
    try {
      const removed = await invoke<string>("remove_lyrics", {
        path: t.path,
        source: src,
      });
      clearDelay(t.path);
      if (current?.path === t.path) {
        lyrics = [];
        synced = false;
        lyricsSource = null;
      }
      await reloadLyrics(t);
      notify(
        src === "embedded"
          ? "Removed the lyrics from the song"
          : "Deleted the .lrc file",
        async () => {
          try {
            await invoke("restore_lyrics", {
              path: t.path,
              text: removed,
              embedInFile: src === "embedded",
            });
            await reloadLyrics(t);
            notify("Lyrics restored");
          } catch (err) {
            notify(
              typeof err === "string" ? err : "Couldn’t restore the lyrics",
            );
          }
        },
      );
    } catch (err) {
      notify(typeof err === "string" ? err : "Couldn’t remove the lyrics");
    } finally {
      lyricsBusy = false;
    }
  }

  async function saveDelay() {
    const t = current;
    const src = lyricsSource;
    const delay = lyricsDelay;
    if (!t || !src || !synced || delay === 0 || lyricsBusy) return;
    lyricsBusy = true;
    try {
      const text = await invoke<string>("save_lyrics_delay", {
        path: t.path,
        source: src,
        delay,
      });
      clearDelay(t.path);
      if (current?.path === t.path) applyLyrics(text);
      notify(
        `Saved ${delay > 0 ? "+" : ""}${delay.toFixed(1)} s into the ${
          src === "embedded" ? "song file" : ".lrc file"
        }`,
      );
    } catch (err) {
      notify(typeof err === "string" ? err : "Couldn’t save the timing");
    } finally {
      lyricsBusy = false;
    }
  }

  async function embedLyrics() {
    const t = current;
    if (!t || lyricsBusy) return;
    lyricsBusy = true;
    try {
      await invoke("embed_sidecar", { path: t.path });
      if (current?.path === t.path) lyricsSource = "embedded";
      notify("Lyrics moved into the song");
    } catch (err) {
      notify(typeof err === "string" ? err : "Couldn’t embed the lyrics");
    } finally {
      lyricsBusy = false;
    }
  }

  async function findLyrics(timedOnly = false) {
    const t = current;
    if (!t || lyricsBusy) return;
    lyricsBusy = true;
    try {
      const res = await invoke<{
        text: string;
        embedded: boolean;
        embed_error: string | null;
        timed: boolean;
        length_diff: number | null;
      }>("fetch_lyrics", {
        path: t.path,
        embedInFile: embedLyricsPref,
        timedOnly,
        title: t.title,
        artist: t.artist,
        album: t.album,
      });
      clearDelay(t.path);
      if (current?.path === t.path) {
        lyricsSource = res.embedded ? "embedded" : "file";
        applyLyrics(res.text);
      }
      const where = res.embedded
        ? "Lyrics embedded in the song"
        : res.embed_error
          ? `Couldn’t embed (${res.embed_error}). Saved as a .lrc file instead`
          : "Lyrics saved as a .lrc file next to the song";
      const timing = !res.timed
        ? "No timed version exists yet, so these have no timing. Search again later"
        : res.length_diff !== null && res.length_diff > 3
          ? `Song length differs by ${Math.round(res.length_diff)} s. Use the timing buttons if it’s off`
          : "";
      notify([where, timing].filter(Boolean).join(" · "));
    } catch (err) {
      notify(typeof err === "string" ? err : "Couldn’t find lyrics");
    } finally {
      lyricsBusy = false;
    }
  }

  const lyricsDelay = $derived(current ? (lyricDelays[current.path] ?? 0) : 0);

  function nudgeLyrics(by: number) {
    if (!current) return;
    const v = Math.round((lyricsDelay + by) * 10) / 10;
    const next = { ...lyricDelays };
    if (v === 0) delete next[current.path];
    else next[current.path] = v;
    lyricDelays = next;
  }

  const activeLine = $derived.by(() => {
    if (!synced) return -1;
    let found = -1;
    for (let i = 0; i < lyrics.length; i++) {
      if ((lyrics[i].t ?? 0) + lyricsDelay <= shown + 0.2) found = i;
      else break;
    }
    return found;
  });

  $effect(() => {
    const i = activeLine;
    if (view !== "room" || !showRight || rightTab !== "lrc") return;
    if (i < 0 || !lyricsEl) return;
    const el = lyricsEl.querySelector<HTMLElement>(`[data-i="${i}"]`);
    if (el)
      lyricsEl.scrollTo({
        top: el.offsetTop - lyricsEl.clientHeight / 2 + el.clientHeight / 2,
        behavior: "smooth",
      });
  });
</script>

<svelte:window
  bind:innerWidth={winW}
  onkeydown={onKey}
  onkeyup={onKeyUp}
  onpointerup={() => (volDrag = false)}
  onwheel={() => {
    if (ctx) ctx = null;
  }}
  oncontextmenu={(e) => {
    if (!(e.target instanceof HTMLInputElement)) e.preventDefault();
  }}
/>

<main class:app-hidden={docHidden}>
  <div
    class="bg"
    style:background-image={bgCover ? `url("${bgCover}")` : "none"}
  ></div>
  <div class="tint"></div>

  <div class="screen-stack">
    {#if view === "home"}
      <LibraryView
        {library}
        {filteredLibrary}
        {selection}
        {cursor}
        {currentId}
        {playing}
        bind:search
        bind:ytInput
        bind:ytFormat
        bind:embedLyricsPref
        bind:closeToTray
        bind:animatedEq
        bind:addMenuOpen
        bind:activeTab
        bind:browseGroup
        {favorites}
        {playlists}
        {watchedFolders}
        {loading}
        {scanProgress}
        {downloading}
        {downloadProgress}
        {sortKey}
        {sortDir}
        {thumbs}
        bind:homeListEl
        bind:filterEl
        onensureThumb={ensureThumb}
        onsortBy={sortBy}
        onplaySelection={playSelection}
        onaddToQueue={addToQueue}
        onopenEditor={openEditor}
        onremoveSelected={() => removeFromSection(new Set(selection))}
        ondeselect={() => (selection = new Set())}
        onaddFiles={addFiles}
        onaddFolder={addFolder}
        onrescanFolders={rescanFolders}
        onremoveWatchedFolder={removeWatchedFolder}
        onclearWatchedFolders={clearWatchedFolders}
        ondownloadFromYt={downloadFromYt}
        oncancelDownload={cancelDownload}
        onclearLibrary={clearCurrentSection}
        ontoggleFavorite={toggleFavorite}
        oncreatePlaylist={createPlaylist}
        ondeletePlaylist={deletePlaylist}
        onlistKey={listKey}
        onrowClick={rowClick}
        onplayFromLibrary={playFromLibrary}
        onopenContext={openContext}
        ontargetItems={targetItems}
        ontargets={targets}
        onremoveRow={(uids) => removeFromSection(uids)}
        onreorderPlaylist={reorderPlaylist}
      />
    {:else}
      <NowPlayingView
        {queue}
        {selection}
        {cursor}
        {currentId}
        {current}
        {inspected}
        {cover}
        {thumbs}
        {showLeft}
        {showRight}
        bind:rightTab
        {lyrics}
        {synced}
        {activeLine}
        {lyricsSource}
        {lyricsDelay}
        {lyricsBusy}
        bind:embedLyricsPref
        bind:queueListEl
        bind:lyricsEl
        {send}
        {receive}
        onensureThumb={ensureThumb}
        onclearQueue={clearQueue}
        onrevealCurrent={revealCurrent}
        onremoveSelected={() => removeUids(new Set(selection))}
        ondeselect={() => (selection = new Set())}
        onlistKey={listKey}
        onrowClick={rowClick}
        onplayItem={playItem}
        onopenContext={openContext}
        onmoveItems={moveItems}
        onreorderTo={reorderTo}
        onremoveQueueRow={(uids) => removeUids(uids)}
        ontargets={targets}
        onopenLibrary={() => (view = "home")}
        onopenEditor={openEditor}
        onembedLyrics={embedLyrics}
        onfindLyrics={findLyrics}
        onnudgeLyrics={nudgeLyrics}
        onsaveDelay={saveDelay}
        oncopyLyrics={copyLyrics}
        onexportLyrics={exportLyrics}
        onremoveLyrics={removeLyrics}
        onseekTo={seekTo}
      />
    {/if}
  </div>

  <PlayerBar
    bind:view
    {current}
    {cover}
    {shown}
    {progress}
    {dragging}
    {dragPos}
    {hoverPos}
    bind:showRemaining
    {showLeft}
    {showRight}
    {rightTab}
    {playing}
    {shuffle}
    {repeat}
    bind:volume
    bind:volHover
    bind:volDrag
    {volFlash}
    bind:trackEl
    {send}
    {receive}
    onseekDown={seekDown}
    onseekMove={seekMove}
    onseekLeave={seekLeave}
    onseekUp={seekUp}
    onseekKey={seekKey}
    ontoggleLeft={toggleLeft}
    ontoggleRight={toggleRight}
    ontoggleShuffle={toggleShuffle}
    onprev={prev}
    ontoggle={toggle}
    onnext={next}
    oncycleRepeat={cycleRepeat}
    onopenHelp={() => (showHelp = true)}
    onflashVol={flashVol}
  />

  {#if showHelp}
    <ShortcutsModal onclose={() => (showHelp = false)} />
  {/if}

  {#if editor}
    <MetadataEditor
      {editor}
      onsave={saveEditor}
      onclose={() => {
        if (!editor?.busy) editor = null;
      }}
    />
  {/if}

  {#if ctx}
    {@const picked = selectedItems()}
    <ContextMenu
      x={ctx.x}
      y={ctx.y}
      scope={ctx.scope}
      {picked}
      {currentId}
      allFavorited={picked.length > 0 &&
        picked.every((t) => favorites.has(t.path))}
      {playlists}
      {activeTab}
      {activePlaylistId}
      onclose={() => (ctx = null)}
      onplaySelection={playSelection}
      onplayAfterCurrent={playAfterCurrent}
      onaddToQueue={addToQueue}
      onplayItem={playItem}
      onedit={openEditor}
      ontoggleFavorite={toggleFavorite}
      onaddToPlaylist={addToPlaylist}
      onremove={(scope, items) => {
        const uids = new Set(items.map((t) => t.uid));
        if (scope === "library") removeFromSection(uids);
        else removeUids(uids, "queue");
      }}
    />
  {/if}

  {#if toast}
    <div class="toast glass" role="status">
      <span>{toast.msg}</span>
      {#if toast.undo}
        <button class="pill" onclick={() => toast?.undo?.()}>Undo</button>
      {/if}
    </div>
  {/if}
</main>

<style>
  main {
    position: relative;
    height: 100vh;
    display: flex;
    flex-direction: column;
    padding: 14px;
    gap: 14px;
    box-sizing: border-box;
  }
  .bg {
    position: fixed;
    inset: -60px;
    background-size: cover;
    background-position: center;
    filter: blur(70px) saturate(1.6);
    transform: translateZ(0) scale(1.1);
    contain: strict;
    transition: background-image 0.6s;
    z-index: -2;
  }
  .tint {
    position: fixed;
    inset: 0;
    background: rgba(10, 10, 20, 0.45);
    z-index: -1;
  }
  .screen-stack {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: 1fr;
    grid-template-rows: 1fr;
    overflow: visible;
  }
  .screen-stack > :global(*) {
    grid-area: 1 / 1;
    min-height: 0;
    min-width: 0;
  }
  .toast {
    position: fixed;
    left: 50%;
    bottom: 142px;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 8px 8px 16px;
    font-size: 13px;
    z-index: 10;
    max-width: min(90vw, 460px);
    animation: toast-in 0.22s cubic-bezier(0.22, 1, 0.36, 1);
  }
  .toast span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: normal;
  }
  @media (prefers-reduced-motion: reduce) {
    .toast {
      animation: none;
    }
  }
</style>

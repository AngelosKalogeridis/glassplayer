export type Meta = {
  path: string;
  title: string;
  artist: string;
  album: string;
  duration: number;
  year?: number | null;
  genre?: string | null;
  track?: number | null;
  bitrate?: number | null;
  sample_rate?: number | null;
};

export type Item = Meta & { uid: number };
export type Line = { t: number | null; text: string };
export type Toast = { msg: string; undo?: () => void };
export type Snapshot = {
  queue: Item[];
  original: Item[];
  library: Item[];
  currentId: number | null;
};
export type SortKey = "added" | "title" | "album" | "time";

export type Playlist = {
  id: string;
  name: string;
  paths: string[];
};

export type Collections = {
  favorites: string[];
  playlists: Playlist[];
};

export type Session = {
  queue_paths: string[];
  current_path: string | null;
  pos: number;
  shuffle: boolean;
  repeat: "off" | "all" | "one";
};

export type DownloadProgress = {
  percent: number | null;
  stage: string;
};

export type ScanProgress = {
  done: number;
  total: number;
};

export type Editor = {
  items: Item[];
  form: {
    title: string;
    artist: string;
    album: string;
    year: string;
    genre: string;
    track: string;
  };
  coverPreview: string | null;
  coverPath: string | null;
  removeCover: boolean;
  busy: boolean;
  error: string;
};

export const AUDIO_EXTS = [
  "mp3",
  "mp2",
  "flac",
  "wav",
  "ogg",
  "oga",
  "m4a",
  "m4b",
  "mp4",
  "aac",
  "opus",
  "aif",
  "aiff",
  "webm",
  "mka",
  "caf",
  "wma",
] as const;

export const AUDIO_RE =
  /\.(mp3|mp2|flac|wav|ogg|oga|m4a|m4b|mp4|aac|opus|aif|aiff|webm|mka|caf|wma)$/i;

export const SHORTCUT_GROUPS: {
  title: string;
  items: { keys: string[]; what: string }[];
}[] = [
  {
    title: "Playback & media keys",
    items: [
      { keys: ["Space", "Media Play"], what: "Play / pause" },
      { keys: ["Shift+Space", "Media Stop"], what: "Stop" },
      { keys: ["Ctrl+←", "Media Prev"], what: "Previous song" },
      { keys: ["Ctrl+→", "Media Next"], what: "Next song" },
      { keys: ["←", "→"], what: "Seek 5 s back / forward" },
      { keys: ["S"], what: "Shuffle on / off" },
      { keys: ["R"], what: "Repeat: off / all / one" },
      { keys: ["M"], what: "Mute / unmute" },
      { keys: ["T"], what: "Show time left / total length" },
    ],
  },
  {
    title: "Navigation & panels",
    items: [
      { keys: ["Click cover"], what: "Open Now Playing" },
      { keys: ["Esc"], what: "Back to Library" },
      { keys: ["Ctrl+B"], what: "Show / hide queue" },
      { keys: ["Ctrl+I"], what: "Show / hide song info" },
      { keys: ["Ctrl+L"], what: "Show / hide lyrics" },
      { keys: ["Ctrl+F", "/"], what: "Filter songs" },
      { keys: ["?", "F1"], what: "Show / hide shortcuts" },
    ],
  },
  {
    title: "Songs: mouse",
    items: [
      { keys: ["Click"], what: "Select song" },
      { keys: ["Ctrl+Click"], what: "Add / remove from selection" },
      { keys: ["Shift+Click"], what: "Select a range" },
      { keys: ["Double-click"], what: "Play song" },
      { keys: ["Drag"], what: "Reorder queue or drop files/folders" },
    ],
  },
  {
    title: "Songs: keyboard",
    items: [
      { keys: ["↑", "↓"], what: "Move highlight" },
      { keys: ["Shift+↑", "Shift+↓"], what: "Extend selection" },
      { keys: ["Enter"], what: "Play highlighted song" },
      { keys: ["F2"], what: "Edit song info & cover" },
      { keys: ["Alt+↑", "Alt+↓"], what: "Reorder the queue (Now Playing)" },
      { keys: ["Delete"], what: "Remove from the library (or the queue)" },
      { keys: ["Ctrl+A"], what: "Select all" },
      { keys: ["Ctrl+Z"], what: "Undo last removal" },
      { keys: ["Esc"], what: "Clear selection" },
    ],
  },
];

export const fmt = (s: number) => {
  const safe = Number.isFinite(s) && s > 0 ? s : 0;
  return `${Math.floor(safe / 60)}:${String(Math.floor(safe % 60)).padStart(2, "0")}`;
};

export const fileExt = (p: string) =>
  p.split(".").pop()?.toUpperCase() ?? "AUDIO";

export const fileName = (p: string) => p.split(/[\\/]/).pop() ?? p;

/**
 * Cache key for album artwork. Falls back to the song path when artist or album
 * is unknown (common for singles and yt-dlp downloads) so unrelated tracks never
 * collide and display each other's artwork.
 */
export function coverKey(t: Meta): string {
  const artist = t.artist.trim();
  const album = t.album.trim();
  if (
    !artist ||
    !album ||
    artist.toLowerCase() === "unknown artist" ||
    album.toLowerCase() === "unknown album"
  ) {
    return `path:${t.path}`;
  }
  return `${artist}|${album}`;
}

export function parseLyricsText(raw: string | null): {
  lines: Line[];
  synced: boolean;
} {
  if (!raw) {
    return { lines: [], synced: false };
  }
  const stamp = /\[(\d{1,3}):(\d{2}(?:[.:]\d{1,3})?)\]/g;
  const timed: Line[] = [];
  const plain: Line[] = [];
  for (const row of raw.split(/\r?\n/)) {
    const marks = [...row.matchAll(stamp)];
    const text = row.replace(stamp, "").trim();
    if (marks.length) {
      for (const m of marks) {
        timed.push({
          t: +m[1] * 60 + parseFloat(m[2].replace(":", ".")),
          text,
        });
      }
    } else if (!/^\[[a-z]+:.*\]$/i.test(row.trim()) && text) {
      plain.push({ t: null, text });
    }
  }
  if (timed.length) {
    return { lines: timed.sort((a, b) => a.t! - b.t!), synced: true };
  }
  return { lines: plain, synced: false };
}

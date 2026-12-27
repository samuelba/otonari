// A household that does not exist, told the way the server tells it.
import { readFileSync } from "node:fs";

// With another one the app loads itself again.
const VERSION = readFileSync(new URL("../../../version.txt", import.meta.url), "utf8").trim();

const id = (n) => String(n).padStart(22, "0");
export const uri = (kind, n) => `spotify:${kind}:${id(n)}`;
const cover = (n) => `https://i.scdn.co/image/cover-${n}`;

const song = ([title, artist, album, seconds], n) => ({
  uri: uri("track", n + 1),
  title,
  artist,
  album,
  art_url: cover(n),
  duration_ms: seconds * 1000,
});

export const songs = [
  ["Paper Lanterns", "Mira Halden", "Evenings by the Water", 214],
  ["Slow Tram Home", "Harbour Choir", "Last Stop", 187],
  ["The Neighbour's Piano", "Ivo Lindqvist", "Thin Walls", 243],
  ["Rain on the Awning", "Ada Voss", "Small Weather", 201],
  ["Sleepy Little Fox", "The Pillow Band", "Good Night, Everybody", 156],
  ["Kitchen Light", "Mira Halden", "Evenings by the Water", 229],
  ["A Song with a Name That Is Much Too Long for Any Phone", "Somebody and Everybody Else", "Long Names", 3725],
].map(song);

const entry = (kind, n, title, subtitle = "") => ({
  uri: uri(kind, n),
  title,
  subtitle,
  art_url: cover(n),
  ...(kind === "playlist" && { can_change: subtitle === "Alex", is_own: subtitle === "Alex" }),
});

export const playlists = [
  entry("playlist", 1, "Sunday Slow", "Alex"),
  entry("playlist", 2, "Cooking", "Alex"),
  entry("playlist", 3, "Good Night", "Kids"),
  entry("playlist", 4, "Focus", "Robin"),
  entry("playlist", 5, "Summer 2019", "Alex"),
];
export const artists = ["Mira Halden", "Harbour Choir", "Ivo Lindqvist", "Ada Voss"].map((name, n) => entry("artist", n + 1, name));
const albums = [entry("album", 1, "Evenings by the Water", "Mira Halden"), entry("album", 2, "Thin Walls", "Ivo Lindqvist")];

const quiet = { status: "stopped", item: null, profile: null, position_ms: 0, measured_at_ms: 0, shuffle: false, repeat: "off", crossfade: false };
const room = (output, name, volume, more = {}) => ({
  id: output,
  name,
  volume,
  muted: false,
  follows: null,
  default_profile: null,
  playback: quiet,
  ...more,
});
const person = (name, title, more = {}) => ({
  id: name,
  name: title,
  has_sonos: true,
  has_spotify: true,
  login_until: Math.floor(Date.now() / 1000) + 170 * 86400,
  volume_cap: null,
  ...more,
});

export const snapshot = () => ({
  event: "snapshot",
  now_ms: Date.now(),
  local: null,
  searches: {},
  profiles: [person("alex", "Alex"), person("kids", "Kids", { volume_cap: 25 })],
  outputs: [
    room("sonos:RINCON_1", "Living Room", 32, {
      playback: {
        ...quiet,
        status: "playing",
        item: songs[0],
        profile: "alex",
        position_ms: 63_000,
        measured_at_ms: Date.now(),
        shuffle: true,
      },
    }),
    room("sonos:RINCON_2", "Kitchen", 24, { follows: "sonos:RINCON_1" }),
    room("sonos:RINCON_3", "Kids' Bedroom", 12, {
      default_profile: "kids",
      playback: { ...quiet, status: "paused", item: songs[4] },
    }),
    room("sonos:RINCON_4", "Study", 18),
    room("connect:phone", "Robin's Phone", 60, { playback: { ...quiet, crossfade: undefined } }),
  ],
});

const page = (kind, items, next = null) => ({ [kind]: { items, next } });

// `Liked songs` has two parts, so that scrolling loads something.
const answers = {
  mood: ({ offset }) =>
    offset
      ? page("entries", [playlists[0], { ...playlists[1], uri: uri("playlist", 50), title: "The Last One" }])
      : page("entries", playlists, 10),
  station: ({ of }) => page("tracks", [songs.find(({ uri }) => uri === of) ?? songs[0], ...songs.slice(3)]),
  recent_tracks: () => page("tracks", songs),
  top_tracks: () => page("tracks", songs),
  liked_tracks: ({ offset }) =>
    offset ? page("tracks", more(30, offset)) : page("tracks", [...songs, ...more(43, 7)], 50),
  playlists: () => page("entries", playlists),
  top_artists: () => page("entries", artists),
  followed_artists: () => page("entries", artists),
  saved_albums: () => page("entries", albums),
  // Only `Sunday Slow` belongs to Alex. Its fifth song is one that nothing can play.
  tracks: ({ of }) => ({
    tracks: {
      ...page("tracks", songs).tracks,
      order: { places: [0, 1, 2, 3, 5, 6, 7], version: of === uri("playlist", 1) ? "first" : undefined },
    },
  }),
  artist_albums: () => page("entries", albums),
  are_saved: ({ media }) => ({ saved: media.map(() => true) }),
  search: ({ text }) => {
    const all = { tracks: songs, albums, artists, playlists };
    const isWanted = ({ uri }) => (text.startsWith("spotify:") ? uri === text : text !== "nothing");
    return { found: Object.fromEntries(Object.entries(all).map(([kind, list]) => [kind, list.filter(isWanted)])) };
  },
};

const more = (count, start) =>
  Array.from({ length: count }, (_, n) => ({ ...songs[n % songs.length], uri: uri("track", start + n + 1), title: `Song ${start + n + 1}` }));

const picture = (url) => {
  const hue = (Number(url.split("-").pop()) * 67 + 220) % 360;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><defs><linearGradient id="g" x2="0" y2="1"><stop stop-color="hsl(${hue} 45% 38%)"/><stop offset="1" stop-color="hsl(${hue} 45% 58%)"/></linearGradient></defs><rect width="64" height="64" fill="url(#g)"/><circle cx="42" cy="22" r="10" fill="hsl(${hue} 60% 82%)"/></svg>`;
};

// Answers for the server. Returns what the page asked for, and a way to tell it something.
export async function household(page, { first = snapshot(), setup = {}, queue = {}, refuse } = {}) {
  const sent = [];
  let searches = first.searches ?? {};
  let socket;
  await page.routeWebSocket("**/api/events", (route) => {
    socket = route;
    route.send(JSON.stringify({ ...first, searches }));
  });
  await page.route("**/api/**", async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    const body = request.method() === "POST" ? request.postDataJSON() : undefined;
    const json = (json, status = 200) => route.fulfill({ status, json });
    switch (url.pathname) {
      case "/api/session":
        return json({ version: process.env.OTONARI_VERSION ?? VERSION });
      case "/api/art":
        return route.fulfill({ contentType: "image/svg+xml", body: picture(url.searchParams.get("url")) });
      case "/api/queue":
        return json({ items: songs, current: 1, version: 7, read_only: false, ...queue });
      case "/api/ask":
        return json(answers[body.query.ask](body.query));
      case "/api/setup":
        if (!body) {
          return json({
            client_id: "0123456789abcdef0123456789abcdef",
            redirect: "https://otonari.example.com/auth/spotify/callback",
            can_log_in: true,
            agent_address: "https://otonari.example.com/mcp",
            has_agent: false,
            linked: [[3, "alex"]],
            ...setup,
          });
        }
        break;
      case "/api/sonos-accounts":
        return json([
          { serial: 3, favorites: ["Sunday Slow", "Cooking"], suggestion: "alex" },
          { serial: 6, favorites: ["Good Night"], suggestion: "kids" },
        ]);
    }
    sent.push({ path: url.pathname, body });
    const error = await refuse?.(body);
    if (error) return json({ error }, 502);
    switch (url.pathname) {
      case "/api/change-playlist":
        return json({ version: "second" });
      case "/api/searches": {
        const others = (searches[body.profile] ?? []).filter((text) => text !== body.text);
        searches = { ...searches, [body.profile]: body.kept ? [body.text, ...others] : others };
        socket.send(JSON.stringify({ event: "searches_changed", searches }));
        return route.fulfill({ status: 204 });
      }
      case "/api/edit-playlists":
        return json({ playlist: body.edit.playlist ?? uri("playlist", 9) });
      default:
        return route.fulfill({ status: 204 });
    }
  });
  return { sent, searches: () => searches, tell: (event) => socket.send(JSON.stringify(event)), drop: () => socket.close() };
}

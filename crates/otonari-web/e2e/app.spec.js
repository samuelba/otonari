// Against a household that does not exist: what the app shows and what it asks the server for.
import { expect, test } from "@playwright/test";
import { artists, household, snapshot, songs, uri } from "./household.js";

const PHONE = { width: 390, height: 844 };
const TABLET = { width: 820, height: 1180 };
const DESKTOP = { width: 1280, height: 820 };

const STUDY = "sonos:RINCON_4";
const LIVING = "sonos:RINCON_1";

const remember = (page, prefs) =>
  page.addInitScript((prefs) => localStorage.getItem("otonari") ?? localStorage.setItem("otonari", prefs), JSON.stringify(prefs));

const commands = (sent) => sent.filter(({ path }) => path === "/api/command").map(({ body }) => body);

for (const [device, viewport] of Object.entries({ PHONE, TABLET, DESKTOP })) {
  test(`every page fits on a ${device.toLowerCase()}`, async ({ page }) => {
    await page.setViewportSize(viewport);
    const found = [];
    page.on("pageerror", (error) => found.push(error.message));
    page.on("console", (message) => message.type() === "error" && found.push(message.text()));
    await household(page);
    for (const [path, text] of [
      ["/", "Hello, Alex"],
      ["/library/liked", "Slow Tram Home"],
      ["/library/playlists", "Sunday Slow"],
      [`/playlist/${uri("playlist", 1).split(":")[2]}`, "Slow Tram Home"],
      [`/artist/${uri("artist", 1).split(":")[2]}`, "Thin Walls"],
      ["/mix/weeks", "Slow Tram Home"],
      ["/mood/road_trip", "Sunday Slow"],
      [`/station/artist/${uri("artist", 1).split(":")[2]}`, artists[0].title],
      [`/station/track/${uri("track", 2).split(":")[2]}`, "Harbour Choir"],
      ["/rooms", "Study"],
      ["/queue", "In Living Room"],
      ["/playing", "Paper Lanterns"],
      ["/settings", "Who listens"],
      ["/search", "Find something to play."],
      ["/nowhere/else", "There is nothing here"],
    ]) {
      await page.goto(path);
      await expect(page.getByText(text).filter({ visible: true }).first()).toBeVisible();
      const wide = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
      expect(wide, `${path} is wider than the screen`).toBeLessThanOrEqual(0);
    }
    expect(found).toEqual([]);
  });
}

for (const [device, viewport, path] of [
  ["the panel of a desktop", DESKTOP, "/"],
  ["the page of a phone", PHONE, "/rooms"],
]) {
  test(`a long title stays inside its room on ${device}`, async ({ page }) => {
    await page.setViewportSize(viewport);
    const first = snapshot();
    const study = first.outputs.find(({ id }) => id === STUDY);
    study.playback = { ...study.playback, status: "paused", item: songs[6] };
    await household(page, { first });
    await page.goto(path);
    const room = page.locator(".window:visible").filter({ hasText: songs[6].title });
    await expect(room).toBeVisible();
    const spill = await room.evaluate((room) => {
      const edge = Math.min(room.getBoundingClientRect().right, innerWidth);
      return Math.max(...[...room.querySelectorAll("button, .number")].map((part) => part.getBoundingClientRect().right - edge));
    });
    expect(spill).toBeLessThanOrEqual(0);
  });
}

for (const [device, viewport] of Object.entries({ PHONE, TABLET, DESKTOP })) {
  test(`a long title does not widen the player on a ${device.toLowerCase()}`, async ({ page }) => {
    await page.setViewportSize(viewport);
    const first = snapshot();
    const living = first.outputs.find(({ id }) => id === LIVING);
    const title = `${songs[6].title}, `.repeat(4);
    await household(page, { first });
    await page.goto("/playing");
    const player = page.locator(".playing");
    await expect(player.getByRole("heading", { name: songs[0].title })).toBeVisible();
    const places = () =>
      player.evaluate((player) =>
        [...player.querySelectorAll("header > *, .stage, .cover.big, .stage button, .stage input, .stage .number")].map((part) => {
          const { left, right } = part.getBoundingClientRect();
          return [Math.round(left), Math.round(right)];
        }),
      );
    const before = await places();
    living.playback = { ...living.playback, item: { ...songs[0], title, artist: title } };
    await page.reload();
    await expect(player.getByRole("heading", { name: songs[6].title })).toBeVisible();
    expect(await places()).toEqual(before);
    expect(Math.max(...before.flat())).toBeLessThanOrEqual(viewport.width);
  });
}

for (const [device, viewport] of Object.entries({ PHONE, DESKTOP })) {
  test(`a tab that does not play says what to do on a ${device.toLowerCase()}`, async ({ page }) => {
    await page.setViewportSize(viewport);
    const first = snapshot();
    const tab = first.outputs.find(({ id }) => id === "connect:phone");
    tab.name = "Web Player (Chrome)";
    tab.playback = { ...tab.playback, status: "stalled", item: songs[0] };
    await remember(page, { output: tab.id });
    const { tell } = await household(page, { first });
    const hint = page.getByText("Nothing is playing yet. Open the Spotify tab and press play there.").filter({ visible: true });
    await page.goto("/rooms");
    await expect(hint.first()).toBeVisible();
    await page.goto("/playing");
    await expect(hint.first()).toBeVisible();
    await expect(page.getByRole("slider", { name: "Position" }).filter({ visible: true })).toHaveCount(0);
    tell({ event: "output_changed", output: { ...tab, playback: { ...tab.playback, status: "playing", measured_at_ms: Date.now() } } });
    await expect(hint).toHaveCount(0);
    await expect(page.getByRole("slider", { name: "Position" }).filter({ visible: true }).first()).toBeVisible();
  });
}

test("the sidebar leads to every part of the library", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  await household(page);
  await page.goto("/queue");
  const sidebar = page.getByRole("navigation", { name: "Pages" });
  for (const [name, path] of [
    ["Liked songs", "liked"],
    ["Playlists", "playlists"],
    ["Albums", "albums"],
    ["Favourite artists", "artists"],
  ]) {
    const shortcut = sidebar.getByRole("link", { name, exact: true });
    await shortcut.click();
    await expect(page).toHaveURL(new RegExp(`/library/${path}$`));
    await expect(shortcut).toHaveAttribute("aria-current", "page");
  }
  await page.setViewportSize(TABLET);
  await expect(sidebar.getByRole("link", { name: "Library" })).toBeVisible();
  await expect(sidebar.getByRole("link", { name: "Albums" })).toBeHidden();
});

test("nothing plays until a room is chosen", async ({ page }) => {
  await page.setViewportSize(PHONE);
  const { sent } = await household(page);
  await page.goto("/library/liked");
  await page.getByRole("button", { name: /Slow Tram Home/ }).first().click();
  await expect(page.getByText("Choose a room first")).toBeVisible();
  await expect(page).toHaveURL(/\/rooms$/);
  expect(commands(sent)).toEqual([]);
  await page.getByRole("main").getByRole("button", { name: "Study", exact: true }).click();
  await page.getByRole("link", { name: "Library" }).click();
  await page.getByRole("button", { name: /Slow Tram Home/ }).first().click();
  await expect.poll(() => commands(sent).length).toBe(1);
  const [{ output, action }] = commands(sent);
  expect(output).toBe(STUDY);
  expect(action).toMatchObject({ type: "play", profile: "alex", mode: "now" });
  expect(action.media[0]).toBe(songs[1].uri);
  expect(action.media.length).toBe(49);
  expect(action.within).toBeUndefined();
});

test("a song of a playlist says where it is", async ({ page }) => {
  const { sent } = await household(page);
  await remember(page, { output: STUDY });
  await page.goto("/");
  await page.getByRole("link", { name: /Sunday Slow/ }).click();
  await expect(page.getByRole("heading", { name: "Sunday Slow" })).toBeVisible();
  await page.getByRole("main").getByRole("button", { name: /Rain on the Awning Ada Voss/ }).click();
  await expect.poll(() => commands(sent).length).toBe(1);
  expect(commands(sent)[0].action.within).toEqual({ of: uri("playlist", 1), position: 3, length: 7 });
  await page.reload();
  await expect(page.getByRole("heading", { name: "Sunday Slow" })).toBeVisible();
  await page.getByRole("button", { name: "Back" }).click();
  await expect(page.getByRole("heading", { name: "Hello, Alex" })).toBeVisible();
});

test("the rest of a list comes while scrolling", async ({ page }) => {
  await household(page);
  await page.goto("/library/liked");
  await expect(page.getByRole("button", { name: /^\d+ Song 50/ })).toBeAttached();
  await expect(page.getByRole("button", { name: /^\d+ Song 60/ })).not.toBeAttached();
  await page.evaluate(() => scrollTo(0, document.body.scrollHeight));
  await expect(page.getByRole("button", { name: /^\d+ Song 80/ })).toBeAttached();
});

test("a button shows at once what it does, and goes back when that failed", async ({ page }) => {
  let fail;
  const { sent, tell } = await household(page, { refuse: () => fail });
  await remember(page, { output: LIVING });
  await page.goto("/rooms");
  const bar = page.getByRole("contentinfo", { name: "Player" }).filter({ visible: true });
  await bar.getByRole("button", { name: "Pause" }).click();
  await expect(bar.getByRole("button", { name: "Play", exact: true })).toBeVisible();
  await expect.poll(() => commands(sent)).toEqual([{ output: LIVING, action: { type: "pause" } }]);

  fail = "The room does not answer";
  await bar.getByRole("button", { name: "Play", exact: true }).click();
  await expect(page.getByText("The room does not answer")).toBeVisible();
  await expect(bar.getByRole("button", { name: "Play", exact: true })).toBeVisible();

  const { playback } = snapshot().outputs[0];
  tell({ event: "playback_changed", output: LIVING, playback: { ...playback, item: songs[2] } });
  await expect(bar.getByText("The Neighbour's Piano")).toBeVisible();
  await expect(page).toHaveTitle("The Neighbour's Piano · Ivo Lindqvist");
});

test("a volume is sent, and the speaker has the last word", async ({ page }) => {
  const { sent, tell } = await household(page);
  await page.goto("/rooms");
  const slider = page.getByRole("main").getByRole("slider", { name: "Volume of Study" });
  await expect(slider).toHaveValue("18");
  await slider.fill("30");
  await expect.poll(() => commands(sent)).toEqual([{ output: STUDY, action: { type: "set_volume", volume: 30 } }]);
  await expect(slider).toHaveValue("30");
  tell({ event: "volume_changed", output: STUDY, volume: 25, muted: false });
  await expect(slider).toHaveValue("25");
});

test("rooms can be put together", async ({ page }) => {
  const { sent } = await household(page);
  await page.goto("/rooms");
  const rooms = page.getByRole("main");
  const living = rooms.locator(".window", { hasText: "Living Room + Kitchen" });
  await living.getByRole("button", { name: "More" }).click();
  await living.getByRole("button", { name: "+ Study" }).click();
  await living.getByRole("button", { name: "× Kitchen" }).click();
  await living.getByRole("button", { name: "30 min" }).click();
  await expect(page.getByText("Living Room pauses in 30 minutes")).toBeVisible();
  expect(commands(sent)).toEqual([
    { output: STUDY, action: { type: "join", leader: LIVING } },
    { output: "sonos:RINCON_2", action: { type: "leave" } },
    { output: LIVING, action: { type: "start_sleep_timer", minutes: 30 } },
  ]);
  await expect(rooms.locator(".window", { hasText: "Robin's Phone" }).getByRole("button", { name: "More" })).toHaveCount(0);
});

test("songs of a Sonos room can fade into each other", async ({ page }) => {
  const { sent, tell } = await household(page);
  await page.goto("/rooms");
  const living = page.getByRole("main").locator(".window", { hasText: "Living Room + Kitchen" });
  await living.getByRole("button", { name: "More" }).click();
  const crossfade = living.getByRole("group", { name: "Crossfade" });
  await expect(crossfade.getByRole("button", { name: "Off" })).toHaveAttribute("aria-pressed", "true");
  await crossfade.getByRole("button", { name: "On" }).click();
  await expect.poll(() => commands(sent)).toEqual([{ output: LIVING, action: { type: "set_crossfade", crossfade: true } }]);
  const { playback } = snapshot().outputs[0];
  tell({ event: "playback_changed", output: LIVING, playback: { ...playback, crossfade: true } });
  await expect(crossfade.getByRole("button", { name: "On" })).toHaveAttribute("aria-pressed", "true");
  tell({ event: "playback_changed", output: LIVING, playback: { ...playback, crossfade: undefined } });
  await expect(crossfade).toHaveCount(0);
});

test("a jump goes to where the slider was let go", async ({ page }) => {
  const { sent } = await household(page);
  await page.goto("/playing");
  await page.locator(".playing").getByRole("slider", { name: "Position" }).fill("120000");
  await expect.poll(() => commands(sent)).toEqual([{ output: LIVING, action: { type: "seek", position_ms: 120000 } }]);
  await expect(page.locator(".playing .progress .number").first()).toHaveText(/2:0\d/);
});

test("searching waits until somebody stops typing", async ({ page }) => {
  await household(page);
  const asked = [];
  page.on("request", (request) => {
    const query = request.url().endsWith("/api/ask") && request.postDataJSON().query;
    if (query?.ask === "search") asked.push(query.text);
  });
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Hello, Alex" })).toBeVisible();
  await page.keyboard.press("/");
  const field = page.getByRole("searchbox");
  await expect(field).toBeFocused();
  await field.pressSequentially("tram", { delay: 40 });
  await expect(page.getByRole("heading", { name: "Songs" })).toBeVisible();
  expect(asked).toEqual(["tram"]);
  await field.fill("nothing");
  await expect(page.getByText("Nothing found for “nothing”.")).toBeVisible();
});

test("fingers reach what the pointer sees by hovering", async ({ browser }) => {
  const context = await browser.newContext({ viewport: PHONE, hasTouch: true, isMobile: true });
  const page = await context.newPage();
  const { sent } = await household(page);
  await remember(page, { output: STUDY });
  await page.goto("/library/liked");
  await page.getByRole("button", { name: "More for Slow Tram Home" }).tap();
  await page.getByRole("dialog").getByRole("button", { name: "Play next" }).tap();
  await expect(page.getByText("Plays next in Study")).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(commands(sent)[0].action).toMatchObject({ mode: "next", media: [songs[1].uri] });
  await context.close();
});

test("an old connection is replaced", async ({ page }) => {
  const { drop, tell } = await household(page);
  await page.goto("/rooms");
  await expect(page.getByRole("main").getByText("Study")).toBeVisible();
  drop();
  await page.waitForTimeout(1500);
  tell({ event: "output_gone", output: STUDY });
  await expect(page.getByRole("main").getByText("Study")).toHaveCount(0);
});

test("an app that is too old loads itself again, once", async ({ page }) => {
  let loads = 0;
  page.on("load", () => loads++);
  await household(page);
  await page.route("**/api/session", (route) => route.fulfill({ json: { version: "99.0.0" } }));
  await page.goto("/rooms");
  await expect(page.getByRole("main").getByText("Study")).toBeVisible();
  await page.waitForTimeout(500);
  expect(loads).toBe(2);
});

test("the chosen look is there from the start", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await household(page);
  await page.goto("/settings");
  const ground = () => page.evaluate(() => getComputedStyle(document.documentElement).backgroundColor);
  expect(await ground()).toBe("rgb(20, 22, 29)");
  await page.getByRole("button", { name: "Light" }).click();
  expect(await ground()).toBe("rgb(245, 241, 233)");
  await page.reload({ waitUntil: "commit" });
  await page.waitForFunction(() => document.documentElement.dataset.theme === "light");
});

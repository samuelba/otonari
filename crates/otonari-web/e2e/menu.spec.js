// What can be done with a song, an album or a playlist, besides playing it.
import { expect, test } from "@playwright/test";
import { household, playlists, snapshot, songs, uri } from "./household.js";

const PHONE = { width: 390, height: 844 };
const page_of = (kind, n) => `/${kind}/${uri(kind, n).split(":")[2]}`;
const edits = (sent) => sent.filter(({ path }) => path === "/api/edit-playlists").map(({ body }) => body);
const saves = (sent) => sent.filter(({ path }) => path === "/api/save").map(({ body }) => body);
const menu = (page) => page.getByRole("dialog");
const choose = (page, name) => menu(page).getByRole("button", { name, exact: true }).click();

const open = async (page, name) => {
  await page.getByRole("main").getByText(name).first().click({ button: "right" });
  await expect(menu(page)).toBeVisible();
};

test("a song is added to a playlist", async ({ page }) => {
  const { sent } = await household(page);
  await page.goto("/library/liked");
  await open(page, "Slow Tram Home");
  await choose(page, "Add to a playlist…");
  await expect(menu(page).getByRole("button", { name: "Focus" })).toHaveCount(0);
  await choose(page, "Cooking");
  await expect(page.getByText("Added to “Cooking”")).toBeVisible();
  await expect(menu(page)).toHaveCount(0);
  const edit = { type: "add", playlist: uri("playlist", 2), media: [songs[1].uri] };
  expect(edits(sent)).toEqual([{ profile: "alex", edit }]);
});

test("a song starts a new playlist", async ({ page }) => {
  const { sent } = await household(page);
  await page.goto("/library/liked");
  await open(page, "Slow Tram Home");
  await choose(page, "Add to a playlist…");
  await choose(page, "New playlist…");
  const name = page.getByRole("textbox", { name: "Name of the playlist" });
  await expect(name).toBeFocused();
  await expect(menu(page).getByRole("button", { name: "Make it" })).toBeDisabled();
  await name.pressSequentially("Trams / Rain");
  await expect(page).toHaveURL(/liked$/);
  await name.press("Enter");
  await expect(page.getByText("Made the playlist “Trams / Rain”")).toBeVisible();
  expect(edits(sent)[0].edit).toEqual({ type: "create", name: "Trams / Rain", media: [songs[1].uri] });
});

test("an album is saved as an album or as a playlist", async ({ page }) => {
  const { sent } = await household(page);
  await page.route("**/api/ask", (route) =>
    route.request().postDataJSON().query.ask === "are_saved" ? route.fulfill({ json: { saved: [false] } }) : route.fallback(),
  );
  await page.goto("/library/albums");
  await open(page, "Thin Walls");
  await choose(page, "Save as an album");
  await expect(page.getByText("Saved to your library")).toBeVisible();
  expect(saves(sent)).toEqual([{ profile: "alex", media: [uri("album", 2)], saved: true }]);
  await open(page, "Thin Walls");
  await choose(page, "Save as a playlist");
  await expect(page.getByText("Made the playlist “Thin Walls”")).toBeVisible();
  expect(edits(sent)[0].edit).toEqual({ type: "create", name: "Thin Walls", media: [uri("album", 2)] });
});

test("an artist is unfollowed and leaves the library", async ({ page }) => {
  const { sent } = await household(page);
  await page.goto("/library/artists");
  await open(page, "Harbour Choir");
  await choose(page, "Unfollow");
  await expect(page.getByText("You no longer follow this artist")).toBeVisible();
  await expect(page.getByRole("link", { name: /Harbour Choir/ })).toHaveCount(0);
  expect(saves(sent)).toEqual([{ profile: "alex", media: [uri("artist", 2)], saved: false }]);
});

test("an artist is followed on their page", async ({ page }) => {
  const { sent } = await household(page);
  await page.route("**/api/ask", (route) =>
    route.request().postDataJSON().query.ask === "are_saved" ? route.fulfill({ json: { saved: [false] } }) : route.fallback(),
  );
  await page.goto(`/artist/${uri("artist", 3).split(":")[2]}`);
  await page.getByRole("button", { name: /^More for/ }).first().click();
  await choose(page, "Follow");
  await expect(page.getByText("You follow this artist now")).toBeVisible();
  expect(saves(sent)).toEqual([{ profile: "alex", media: [uri("artist", 3)], saved: true }]);
});

test("a playlist gets another name, also on its page", async ({ page }) => {
  const { sent } = await household(page);
  await page.goto("/library/playlists");
  await page.getByRole("link", { name: /Sunday Slow/ }).click();
  await page.getByRole("button", { name: "More for Sunday Slow" }).click();
  await choose(page, "Rename…");
  const name = page.getByRole("textbox", { name: "Name of the playlist" });
  await expect(name).toHaveValue("Sunday Slow");
  await name.fill("Monday Fast");
  await choose(page, "Rename");
  await expect(page.getByRole("heading", { name: "Monday Fast" })).toBeVisible();
  expect(edits(sent)[0].edit).toEqual({ type: "rename", playlist: uri("playlist", 1), name: "Monday Fast" });
});

test("a playlist gets another name on its card", async ({ page }) => {
  await household(page);
  await page.goto("/library/playlists");
  await open(page, "Sunday Slow");
  await choose(page, "Rename…");
  await menu(page).getByRole("textbox").fill("Monday Fast");
  await choose(page, "Rename");
  const card = page.getByRole("link", { name: /Monday Fast/ });
  await expect(page.getByRole("link", { name: /Sunday Slow/ })).toHaveCount(0);
  await card.click();
  await expect(page.getByRole("heading", { name: "Monday Fast" })).toBeVisible();
});

test("a playlist opened from a link has a name and knows whose it is", async ({ page }) => {
  await household(page);
  await page.goto(page_of("playlist", 1));
  await expect(page.getByRole("heading", { name: "Sunday Slow" })).toBeVisible();
  await page.getByRole("button", { name: "More for Sunday Slow" }).click();
  await expect(menu(page).getByRole("button", { name: "Rename…" })).toBeVisible();
});

// `Sunday Slow` is in both libraries, but only Alex owns it.
const share = (page) =>
  page.route("**/api/ask", (route) => {
    const { profile, query } = route.request().postDataJSON();
    const entry = { ...playlists[0], can_change: false, is_own: false };
    const answers = {
      search: { found: { tracks: [], albums: [], artists: [], playlists: [entry] } },
      playlists: { entries: { items: [entry], next: null } },
    };
    const answer = profile === "kids" && answers[query.ask];
    return answer ? route.fulfill({ json: answer }) : route.fallback();
  });
const listen_as = (page, name) => page.getByRole("group", { name: "Library of" }).getByRole("button", { name }).click();
const expect_own = async (page, isOwn) => {
  await page.getByRole("button", { name: "More for Sunday Slow" }).click();
  await expect(menu(page).getByRole("button", { name: "Add to the queue" })).toBeVisible();
  for (const name of [/^Rename/, /^Delete/]) {
    await expect(menu(page).getByRole("button", { name })).toHaveCount(isOwn ? 1 : 0);
  }
  await page.keyboard.press("Escape");
};

test("the page of a playlist knows whose it is after switching people", async ({ page }) => {
  await household(page);
  await share(page);
  await page.goto("/library/playlists");
  await page.getByRole("link", { name: /Sunday Slow/ }).click();
  await expect_own(page, true);
  await listen_as(page, "Kids");
  await expect_own(page, false);
  await listen_as(page, "Alex");
  await expect_own(page, true);
});

test("the card of a playlist knows whose it is after switching people", async ({ page }) => {
  await household(page);
  await share(page);
  await page.goto("/library/playlists");
  await listen_as(page, "Kids");
  await expect(page.getByRole("link", { name: /Cooking/ })).toHaveCount(0);
  await listen_as(page, "Alex");
  await expect(page.getByRole("link", { name: /Cooking/ })).toBeVisible();
  await expect_own(page, true);
  // Both lists are known now, so one follows the other at once.
  await listen_as(page, "Kids");
  await expect(page.getByRole("link", { name: /Cooking/ })).toHaveCount(0);
  await expect_own(page, false);
  await page.getByRole("link", { name: /Sunday Slow/ }).click();
  await expect_own(page, false);
});

test("a playlist is looked up again after a login to another account", async ({ page }) => {
  const { tell } = await household(page);
  await page.goto("/library/playlists");
  await page.getByRole("link", { name: /Sunday Slow/ }).click();
  await expect_own(page, true);
  await page.route("**/api/ask", (route) => {
    const { query } = route.request().postDataJSON();
    if (query.ask !== "search") return route.fallback();
    const entry = { ...playlists[0], can_change: false, is_own: false };
    return route.fulfill({ json: { found: { tracks: [], albums: [], artists: [], playlists: [entry] } } });
  });
  const { profiles } = snapshot();
  const asked = page.waitForResponse((answer) => answer.request().postData()?.includes('"search"') ?? false);
  tell({ event: "profiles_changed", profiles: profiles.map((one) => ({ ...one, login_until: one.login_until + 9 })) });
  await asked;
  await expect_own(page, false);
});

test("a playlist without a known name asks for one before it is copied", async ({ page }) => {
  const { sent } = await household(page);
  await page.route("**/api/ask", (route) =>
    route.request().postDataJSON().query.ask === "search" ? route.fulfill({ status: 502, json: { error: "no" } }) : route.fallback(),
  );
  await page.goto(page_of("playlist", 1));
  await page.getByRole("button", { name: "More for Playlist" }).click();
  await choose(page, "Save a copy");
  const name = page.getByRole("textbox", { name: "Name of the playlist" });
  await expect(name).toHaveValue("");
  await name.fill("Copy");
  await choose(page, "Make it");
  await expect(page.getByText("Made the playlist “Copy”")).toBeVisible();
  expect(edits(sent)).toHaveLength(1);
});

test("keys do nothing behind a menu", async ({ page }) => {
  const { sent } = await household(page);
  await page.goto("/library/playlists");
  await open(page, "Sunday Slow");
  await choose(page, "Delete this playlist…");
  await expect(menu(page).getByRole("button", { name: "Cancel" })).toBeFocused();
  await menu(page).getByText("Sunday Slow").click();
  const before = sent.length;
  for (const key of ["Control+ArrowRight", "Control+k", "/", "Space"]) await page.keyboard.press(key);
  await expect(menu(page)).toBeVisible();
  await expect(page).toHaveURL(/playlists$/);
  expect(sent.slice(before)).toEqual([]);
});

test("selecting the name may end outside", async ({ page }) => {
  await household(page);
  await page.goto("/library/playlists");
  await open(page, "Sunday Slow");
  await choose(page, "Rename…");
  const box = await menu(page).getByRole("textbox").boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(5, 5);
  await page.mouse.up();
  await expect(menu(page).getByRole("textbox")).toHaveValue("Sunday Slow");
  await page.mouse.click(5, 5);
  await expect(menu(page)).toHaveCount(0);
});

test("fingers find the menu of cards and recent songs", async ({ browser }) => {
  const context = await browser.newContext({ viewport: PHONE, hasTouch: true, isMobile: true });
  const page = await context.newPage();
  await household(page);
  await page.goto("/");
  await page.locator(".recent").first().getByRole("button", { name: /^More for/ }).tap();
  await choose(page, "Add to a playlist…");
  await choose(page, "Close");
  await expect(menu(page)).toHaveCount(0);
  await page.locator(".tile").getByRole("button", { name: /^More for/ }).first().tap();
  await expect(menu(page)).toBeVisible();
  await context.close();
});

test("a finger that rests on the grip opens no menu", async ({ page }) => {
  await household(page);
  await page.goto(page_of("playlist", 1));
  const grip = page.getByRole("button", { name: /^Move / }).first();
  await grip.dispatchEvent("contextmenu");
  await expect(menu(page)).toHaveCount(0);
});

test("a playlist is only deleted after a question", async ({ page }) => {
  const { sent } = await household(page);
  await page.goto("/library/playlists");
  await page.getByRole("link", { name: /Sunday Slow/ }).click();
  await page.getByRole("button", { name: "More for Sunday Slow" }).click();
  await choose(page, "Delete this playlist…");
  await choose(page, "Cancel");
  expect(saves(sent)).toEqual([]);
  await page.getByRole("button", { name: "More for Sunday Slow" }).click();
  await choose(page, "Delete this playlist…");
  await choose(page, "Delete");
  await expect(page).toHaveURL(/library\/playlists$/);
  await expect(page.getByText("Deleted the playlist")).toBeVisible();
  await expect(page.getByRole("link", { name: /Sunday Slow/ })).toHaveCount(0);
  expect(saves(sent)).toEqual([{ profile: "alex", media: [uri("playlist", 1)], saved: false }]);
});

test("only own playlists can be renamed and lose songs", async ({ page }) => {
  const { sent } = await household(page);
  await page.goto("/library/playlists");
  await open(page, "Focus");
  await expect(menu(page).getByRole("button", { name: "Remove from your library" })).toBeEnabled();
  await expect(menu(page).getByRole("button", { name: /Rename|Delete/ })).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(menu(page)).toHaveCount(0);

  await page.goto(page_of("playlist", 1));
  await open(page, "Slow Tram Home");
  await choose(page, "Remove from this playlist");
  await expect(page.getByRole("main").getByText("Slow Tram Home")).toHaveCount(0);
  const change = { playlist: uri("playlist", 1), step: { type: "remove", track: songs[1].uri }, version: "first" };
  const changes = () => sent.filter(({ path }) => path === "/api/change-playlist").map(({ body }) => body.change);
  await expect.poll(changes).toEqual([change]);
});

test("a menu stays in the window and gives the focus back", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 600 });
  await household(page);
  await page.goto("/library/playlists");
  await expect(page.getByRole("link", { name: /Summer 2019/ })).toBeVisible();
  const card = page.getByRole("button", { name: "More for Summer 2019" });
  await card.focus();
  await card.press("Enter");
  await expect(menu(page).getByRole("button", { name: "Play now" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(card).toBeFocused();
  await page.goto("/library/liked");
  const row = page.getByRole("button", { name: /Kitchen Light/ }).first();
  await row.scrollIntoViewIfNeeded();
  const { width } = await row.boundingBox();
  await row.click({ button: "right", position: { x: width - 5, y: 10 } });
  const box = await menu(page).locator("> div").boundingBox();
  expect(box.x).toBeGreaterThanOrEqual(0);
  expect(box.x + box.width).toBeLessThanOrEqual(1280);
  expect(box.y).toBeGreaterThanOrEqual(0);
  expect(box.y + box.height).toBeLessThanOrEqual(600);
  await page.mouse.click(5, 5);
  await expect(menu(page)).toHaveCount(0);
});

test("what plays has the same menu", async ({ page }) => {
  await page.setViewportSize(PHONE);
  await household(page);
  await page.goto("/playing");
  await page.locator(".playing .what").getByRole("button", { name: "More for Paper Lanterns" }).click();
  await choose(page, "Add to a playlist…");
  for (const { title, can_change } of playlists) {
    await expect(menu(page).getByRole("button", { name: title })).toHaveCount(can_change ? 1 : 0);
  }
});

test("playlists that do not load can be asked for again", async ({ page }) => {
  await household(page);
  let asked = 0;
  await page.route("**/api/ask", (route) => {
    if (route.request().postDataJSON().query.ask !== "playlists") return route.fallback();
    asked += 1;
    return asked === 1 ? route.fulfill({ status: 502, json: { error: "Spotify is busy" } }) : route.fallback();
  });
  await page.goto("/library/liked");
  await open(page, "Slow Tram Home");
  await choose(page, "Add to a playlist…");
  await expect(menu(page).getByText("Spotify is busy")).toBeVisible();
  await page.waitForTimeout(300);
  expect(asked).toBe(1);
  await choose(page, "Try again");
  await expect(menu(page).getByRole("button", { name: "Cooking" })).toBeVisible();
});

test("more playlists that do not load can be asked for again", async ({ page }) => {
  await household(page);
  let asked = 0;
  await page.route("**/api/ask", (route) => {
    const { query } = route.request().postDataJSON();
    if (query.ask !== "playlists") return route.fallback();
    if (!query.offset) return route.fulfill({ json: { entries: { items: playlists, next: 50 } } });
    asked += 1;
    if (asked === 1) return route.fulfill({ status: 502, json: { error: "Spotify is busy" } });
    const last = { ...playlists[0], uri: uri("playlist", 77), title: "The Last One" };
    return route.fulfill({ json: { entries: { items: [last], next: null } } });
  });
  await page.goto("/library/liked");
  await open(page, "Slow Tram Home");
  await choose(page, "Add to a playlist…");
  await expect(menu(page).getByText("Spotify is busy")).toBeVisible();
  await page.waitForTimeout(300);
  expect(asked).toBe(1);
  await choose(page, "Try again");
  await expect(menu(page).getByRole("button", { name: "The Last One" })).toBeVisible();
});

// Putting songs in another order, with a mouse, a finger and the keyboard.
import { expect, test } from "@playwright/test";
import { household, snapshot, songs, uri } from "./household.js";

const LIVING = "sonos:RINCON_1";
const PLAYLIST = `/playlist/${uri("playlist", 1).split(":").pop()}`;
const DESKTOP = { width: 1000, height: 820 };
const PHONE = { width: 390, height: 844 };
const TITLES = songs.map(({ title }) => title);

const rows = (page) => page.getByRole("main").locator(".tracks .track");
const titles = (page) => rows(page).locator(".title").allTextContents();
const grip = (page, row) => rows(page).nth(row).getByRole("button", { name: /^Move / });
const commands = (sent) => sent.filter(({ path }) => path === "/api/command").map(({ body }) => body.action);
const changes = (sent) => sent.filter(({ path }) => path === "/api/change-playlist").map(({ body }) => body.change);

const moved = (from, before) => {
  const titles = [...TITLES];
  const [title] = titles.splice(from, 1);
  titles.splice(before > from ? before - 1 : before, 0, title);
  return titles;
};

async function open(page, path, options) {
  const home = await household(page, options);
  await page.addInitScript((output) => localStorage.setItem("otonari", JSON.stringify({ output })), LIVING);
  await page.goto(path);
  await expect(rows(page)).toHaveCount(options?.queue?.items?.length ?? songs.length);
  return home;
}

const middle = async (locator) => {
  const { x, y, width, height } = await locator.boundingBox();
  return [x + width / 2, y + height / 2, height];
};

// Takes hold of a row and carries it over so many others.
async function lift(page, row, by) {
  const [x, y, height] = await middle(rows(page).nth(row));
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x, y + by * height, { steps: 8 });
}

async function phone(browser, path) {
  const context = await browser.newContext({ viewport: PHONE, hasTouch: true, isMobile: true, serviceWorkers: "block" });
  const page = await context.newPage();
  const home = await open(page, path);
  const devtools = await context.newCDPSession(page);
  const touch = (type, x, y) =>
    devtools.send("Input.dispatchTouchEvent", { type, touchPoints: type === "touchEnd" ? [] : [{ x, y }] });
  const hold = async (x, y, dy) => {
    await touch("touchStart", x, y);
    for (let step = 1; step <= 10; step++) await touch("touchMove", x, y + (dy * step) / 10);
  };
  return { ...home, context, page, hold, letGo: () => touch("touchEnd") };
}

test("a song of the queue is dragged to another place", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  const { sent } = await open(page, "/queue");
  await lift(page, 1, 2);
  await expect(rows(page).nth(1)).toHaveClass(/held/);
  await page.mouse.up();
  await expect.poll(() => titles(page)).toEqual(moved(1, 4));
  await expect(page.locator(".held, .sorting")).toHaveCount(0);
  await expect.poll(() => commands(sent)).toEqual([{ type: "move_in_queue", position: 2, before: 5, version: 7 }]);

  await lift(page, 3, -3);
  await page.mouse.up();
  await expect.poll(() => titles(page)).toEqual([TITLES[1], TITLES[0], ...TITLES.slice(2)]);
  await expect.poll(() => commands(sent).at(-1)).toEqual({ type: "move_in_queue", position: 4, before: 1, version: 8 });
});

test("the current song stays marked when others pass it", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  await open(page, "/queue");
  await lift(page, 2, -2);
  await page.mouse.up();
  await expect(rows(page).nth(1)).toHaveAttribute("aria-current", "true");
  await expect(rows(page).nth(1)).toContainText(TITLES[0]);
});

test("a click still plays, and a drag does not", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  const { sent } = await open(page, "/queue");
  const [x, y] = await middle(rows(page).nth(2));
  await lift(page, 2, 1);
  await expect(rows(page).nth(2)).toHaveClass(/held/);
  await page.mouse.move(x, y, { steps: 5 });
  await page.mouse.up();
  await page.waitForTimeout(100);
  expect(commands(sent)).toEqual([]);
  await rows(page).nth(2).click();
  await expect.poll(() => commands(sent)).toEqual([{ type: "play_from_queue", position: 3, version: 7 }]);
});

test("a drag goes on when the song changes, and ends when the queue does", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  const queue = {};
  const { sent, tell } = await open(page, "/queue", { queue });
  const { playback } = snapshot().outputs[0];
  await lift(page, 4, 1);
  queue.current = 2;
  tell({ event: "playback_changed", output: LIVING, playback: { ...playback, item: songs[1] } });
  await expect(rows(page).nth(1)).toHaveAttribute("aria-current", "true");
  await expect(rows(page).nth(4)).toHaveClass(/held/);
  queue.version = 8;
  queue.items = songs.slice(1);
  tell({ event: "queue_changed", output: LIVING });
  await expect(rows(page)).toHaveCount(6);
  await expect(page.locator(".held")).toHaveCount(0);
  await page.mouse.up();
  await page.waitForTimeout(100);
  expect(commands(sent)).toEqual([]);
});

test("a queue that was not changed looks as before", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  await open(page, "/queue", { refuse: () => "The queue has changed" });
  await lift(page, 0, 3);
  await page.mouse.up();
  await expect.poll(() => titles(page)).toEqual(TITLES);
  await expect(page.getByText("The queue has changed")).toBeVisible();
});

test("a queue that is still growing or belongs to another app stays as it is", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  const queue = { coming: 12 };
  const { sent } = await open(page, "/queue", { queue });
  await expect(rows(page).getByRole("button", { name: /^Move / })).toHaveCount(0);
  await lift(page, 1, 2);
  await expect(page.locator(".held")).toHaveCount(0);
  await page.mouse.up();
  Object.assign(queue, { coming: 0, read_only: true });
  await page.reload();
  await expect(rows(page)).toHaveCount(7);
  await expect(rows(page).getByRole("button", { name: /^Move / })).toHaveCount(0);
  expect(commands(sent)).toEqual([]);
});

test("a long queue scrolls while a song is held at its edge", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  const items = Array.from({ length: 60 }, (_, n) => ({ ...songs[n % 7], uri: uri("track", n + 1), title: `Song ${n + 1}` }));
  const { sent } = await open(page, "/queue", { queue: { items } });
  const [x, y] = await middle(rows(page).nth(0));
  const below = await page.evaluate(() => parseFloat(getComputedStyle(document.documentElement).scrollPaddingBottom) || 0);
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x, DESKTOP.height - below - 5, { steps: 5 });
  await expect.poll(() => page.evaluate(() => scrollY), { timeout: 10_000 }).toBeGreaterThan(800);
  await page.mouse.up();
  await expect.poll(() => commands(sent).length).toBe(1);
  const [{ position, before }] = commands(sent);
  expect(position).toBe(1);
  expect(before).toBeGreaterThan(20);
  expect((await titles(page))[before - 2]).toBe("Song 1");
});

test("a song of an own playlist is dragged to another place", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  const { sent } = await open(page, PLAYLIST);
  await lift(page, 5, -2);
  await page.mouse.up();
  await expect.poll(() => titles(page)).toEqual(moved(5, 3));
  await expect.poll(() => changes(sent)).toEqual([
    { playlist: uri("playlist", 1), step: { type: "move", position: 6, before: 3 }, version: "first" },
  ]);
  await lift(page, 0, 1);
  await page.mouse.up();
  await expect.poll(() => changes(sent).at(-1)).toMatchObject({ step: { position: 0, before: 2 }, version: "second" });
});

test("a playlist that was not changed is loaded again", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  await open(page, PLAYLIST, { refuse: () => "Spotify does not answer" });
  await lift(page, 0, 2);
  await page.mouse.up();
  await expect(page.getByText("Spotify does not answer")).toBeVisible();
  await expect.poll(() => titles(page)).toEqual(TITLES);
});

test("a second change of a playlist waits for the first one", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  let confirm;
  const first = new Promise((resolve) => (confirm = resolve));
  const { sent } = await open(page, PLAYLIST, { refuse: () => first });
  await grip(page, 0).focus();
  await page.keyboard.press("ArrowDown");
  await expect(grip(page, 1)).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(grip(page, 2)).toBeFocused();
  await expect.poll(() => titles(page)).toEqual(moved(0, 3));
  expect(changes(sent)).toHaveLength(1);
  confirm();
  await expect.poll(() => changes(sent)).toMatchObject([
    { step: { position: 0, before: 2 }, version: "first" },
    { step: { position: 1, before: 3 }, version: "second" },
  ]);
  await expect.poll(() => titles(page)).toEqual(moved(0, 3));
});

test("a held song is let go when its playlist is loaded again", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  let fail;
  const answer = new Promise((resolve) => (fail = resolve));
  const { sent } = await open(page, PLAYLIST, { refuse: () => answer });
  await lift(page, 0, 2);
  await page.mouse.up();
  await lift(page, 4, 1);
  await expect(rows(page).nth(4)).toHaveClass(/held/);
  fail("Spotify does not answer");
  await expect(page.locator(".held")).toHaveCount(0);
  await page.mouse.up();
  await expect.poll(() => titles(page)).toEqual(TITLES);
  expect(changes(sent)).toHaveLength(1);
});

test("lists of others and liked songs keep their order", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  const { sent } = await open(page, PLAYLIST.replace(/1$/, "2"));
  await lift(page, 0, 2);
  await expect(page.locator(".held")).toHaveCount(0);
  await page.mouse.up();
  await page.goto("/library/liked");
  await expect(rows(page).first()).toBeVisible();
  await expect(rows(page).getByRole("button", { name: /^Move / })).toHaveCount(0);
  expect(changes(sent)).toEqual([]);
});

for (const path of ["/queue", PLAYLIST]) {
  test(`a finger drags by the grip and scrolls elsewhere on ${path.split("/")[1]}`, async ({ browser }) => {
    const { context, page, sent, hold, letGo } = await phone(browser, path);
    const [x, y, height] = await middle(rows(page).nth(1));
    await hold(x, y, 2 * height);
    await expect(page.locator(".held")).toHaveCount(0);
    await letGo();
    const [gripX, gripY] = await middle(grip(page, 1));
    await hold(gripX, gripY, 2 * height);
    await expect(rows(page).nth(1)).toHaveClass(/held/);
    await letGo();
    await expect.poll(() => titles(page)).toEqual(moved(1, 4));
    await expect.poll(() => commands(sent).length + changes(sent).length).toBe(1);
    await context.close();
  });
}

test("the arrow keys move a song and keep hold of it", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  const { sent } = await open(page, "/queue");
  await grip(page, 1).focus();
  await page.keyboard.press("ArrowDown");
  await expect.poll(() => titles(page)).toEqual(moved(1, 3));
  await expect(grip(page, 2)).toBeFocused();
  await page.keyboard.press("ArrowUp");
  await expect.poll(() => titles(page)).toEqual(TITLES);
  await expect(grip(page, 1)).toBeFocused();
  await expect.poll(() => commands(sent)).toEqual([
    { type: "move_in_queue", position: 2, before: 4, version: 7 },
    { type: "move_in_queue", position: 3, before: 2, version: 8 },
  ]);
});

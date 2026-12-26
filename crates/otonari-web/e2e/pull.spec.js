// Pulling the menu and the big player down with a finger.
import { expect, test } from "@playwright/test";
import { household, playlists, snapshot, songs, uri } from "./household.js";

const PHONE = { width: 390, height: 844 };
const LIVING_ROOM = "sonos:RINCON_1";

const menu = (page) => page.getByRole("dialog");
const panel = (page) => page.locator(".sheet > div");
const player = (page) => page.locator(".playing");
const top = async (locator) => (await locator.boundingBox()).y;
const behind = (page) => page.locator(".shell > main");
const handle = (locator) => locator.evaluate((it) => getComputedStyle(it, "::before").content !== "none");
// Until it does not move any more.
const settled = (locator) => locator.evaluate((it) => Promise.all(it.getAnimations().map((move) => move.finished)));
// How much of the page is seen above the player.
const GAP = 12;

async function phone(browser, path, viewport = PHONE) {
  const context = await browser.newContext({ viewport, hasTouch: true, isMobile: true, serviceWorkers: "block" });
  const page = await context.newPage();
  const home = await household(page);
  await page.goto(path);
  const devtools = await context.newCDPSession(page);
  const touch = (type, x, y) =>
    devtools.send("Input.dispatchTouchEvent", { type, touchPoints: type === "touchEnd" ? [] : [{ x, y }] });
  // Goes so far from the middle of something, and stays there.
  const pull = async (locator, dy, { steps = 10, dx = 0 } = {}) => {
    const box = await locator.boundingBox();
    const [x, y] = [box.x + box.width / 2, box.y + box.height / 2];
    await touch("touchStart", x, y);
    for (let step = 1; step <= steps; step++) await touch("touchMove", x + (dx * step) / steps, y + (dy * step) / steps);
  };
  const letGo = () => touch("touchEnd");
  const rest = () => page.waitForTimeout(200);
  return { ...home, context, page, pull, letGo, rest };
}

async function withMenu(browser, viewport) {
  const it = await phone(browser, "/library/liked", viewport);
  await it.page.getByRole("button", { name: "More for Slow Tram Home" }).tap();
  await expect(menu(it.page).getByRole("button", { name: "Play now" })).toBeVisible();
  await settled(panel(it.page));
  return it;
}

async function withPlayer(browser) {
  const it = await phone(browser, "/library/liked");
  await it.page.locator(".mini .now").tap();
  await expect(player(it.page)).toBeVisible();
  await settled(player(it.page));
  return it;
}

test("a menu is pulled down, also by its buttons", async ({ browser }) => {
  const { context, page, sent, pull, letGo, rest } = await withMenu(browser);
  const before = sent.length;
  for (const part of [panel(page).locator(".about"), menu(page).getByRole("button", { name: "Play now" })]) {
    const start = await top(panel(page));
    await pull(part, 200);
    await expect.poll(() => top(panel(page))).toBeCloseTo(start + 200, 0);
    await rest();
    await letGo();
    await expect(menu(page)).toHaveCount(0);
    await page.getByRole("button", { name: "More for Slow Tram Home" }).tap();
    await expect(menu(page)).toBeVisible();
    await expect.poll(() => top(panel(page))).toBeCloseTo(start, 0);
  }
  expect(sent.slice(before)).toEqual([]);
  await context.close();
});

test("a menu that is hardly pulled goes back", async ({ browser }) => {
  const { context, page, pull, letGo, rest } = await withMenu(browser);
  const start = await top(panel(page));
  await pull(panel(page).locator(".about"), 50);
  await rest();
  await letGo();
  await expect.poll(() => top(panel(page))).toBeCloseTo(start, 0);
  await expect(menu(page)).toBeVisible();
  await context.close();
});

test("a quick pull is enough", async ({ browser }) => {
  const { context, page, pull, letGo } = await withMenu(browser);
  await pull(panel(page).locator(".about"), 90, { steps: 3 });
  await letGo();
  await expect(menu(page)).toHaveCount(0);
  await context.close();
});

test("a menu that is scrolled scrolls back first", async ({ browser }) => {
  const { context, page, pull, letGo, rest } = await withMenu(browser, { width: 390, height: 360 });
  const choices = menu(page).locator(".choices");
  const start = await top(panel(page));
  await pull(choices, -120);
  await letGo();
  await expect.poll(() => choices.evaluate((it) => it.scrollTop)).toBeGreaterThan(50);
  await rest();
  await pull(choices, 140);
  expect(await top(panel(page))).toBeCloseTo(start, 0);
  await letGo();
  await expect.poll(() => choices.evaluate((it) => it.scrollTop)).toBeLessThan(50);
  await expect(menu(page)).toBeVisible();
  await context.close();
});

test("panels for fingers have a handle", async ({ browser }) => {
  const { context, page } = await withMenu(browser);
  expect(await handle(panel(page))).toBe(true);
  await page.keyboard.press("Escape");
  await page.locator(".mini .now").tap();
  await expect(player(page)).toBeVisible();
  expect(await handle(player(page))).toBe(true);
  await context.close();
});

// Notes what begins to slide.
const watch = (page) =>
  page.evaluate(() => {
    window.slid = [];
    addEventListener("transitionrun", ({ target, propertyName }) => {
      if (propertyName === "translate") slid.push(target.matches(".playing") ? "player" : "menu");
    });
  });
const slid = (page) => page.evaluate(() => window.slid);

test("panels for fingers slide up", async ({ browser }) => {
  const { context, page } = await phone(browser, "/library/liked");
  await watch(page);
  await page.getByRole("button", { name: "More for Slow Tram Home" }).tap();
  await expect.poll(() => slid(page)).toEqual(["menu"]);
  await settled(panel(page));
  const { y, height } = await panel(page).boundingBox();
  expect(y + height).toBeCloseTo(PHONE.height, 0);
  // The focus goes into the menu while that is still below the window.
  await expect(menu(page).locator(":focus")).toHaveCount(1);
  expect(await page.locator(".sheet").evaluate((it) => it.scrollTop)).toBe(0);
  await page.keyboard.press("Escape");
  await page.locator(".mini .now").tap();
  await expect.poll(() => slid(page)).toEqual(["menu", "player"]);
  await settled(player(page));
  expect(await top(player(page))).toBeCloseTo(GAP, 0);
  await context.close();
});

test("panels slide down when they are closed with a button", async ({ browser }) => {
  const { context, page } = await withMenu(browser);
  await watch(page);
  await menu(page).getByRole("button", { name: "Close" }).tap();
  await expect(menu(page)).toHaveCount(0);
  expect(await slid(page)).toEqual(["menu"]);
  await page.locator(".mini .now").tap();
  await expect(player(page)).toBeVisible();
  await settled(player(page));
  // Twice, because that must not go back two pages.
  await player(page).getByRole("button", { name: "Close" }).evaluate((it) => (it.click(), it.click()));
  await expect(player(page)).toHaveCount(0);
  expect(await slid(page)).toEqual(["menu", "player", "player"]);
  await page.waitForTimeout(400);
  await expect(page).toHaveURL(/library\/liked$/);
  await context.close();
});

test("panels do not slide for whoever wants less motion", async ({ browser }) => {
  const { context, page } = await phone(browser, "/library/liked");
  await page.emulateMedia({ reducedMotion: "reduce" });
  await watch(page);
  await page.locator(".mini .now").tap();
  await expect(player(page)).toBeVisible();
  expect(await top(player(page))).toBeCloseTo(GAP, 0);
  await player(page).getByRole("button", { name: "Close" }).tap();
  await expect(player(page)).toHaveCount(0);
  expect(await slid(page)).toEqual([]);
  await context.close();
});

test("a pointer sees no handle and no gap", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await household(page);
  await page.goto("/library/liked");
  await watch(page);
  await page.getByRole("button", { name: "More for Slow Tram Home" }).click();
  await expect(menu(page)).toBeVisible();
  expect(await handle(panel(page))).toBe(false);
  await page.keyboard.press("Escape");
  await page.locator(".bar .now").click();
  await expect(player(page)).toBeVisible();
  expect(await handle(player(page))).toBe(false);
  expect(await top(player(page))).toBe(0);
  await player(page).getByRole("button", { name: "Close" }).click();
  await expect(player(page)).toHaveCount(0);
  expect(await slid(page)).toEqual([]);
});

test("the page stays as it was behind the player", async ({ browser }) => {
  const { context, page, pull, letGo } = await phone(browser, "/library/liked", { width: 390, height: 360 });
  const row = behind(page).getByText("Slow Tram Home").first();
  await expect(row).toBeVisible();
  await page.evaluate(() => scrollTo(0, 90));
  await expect.poll(() => page.evaluate(() => scrollY)).toBe(90);
  await row.evaluate((it) => (it.isTheSame = true));
  await page.locator(".mini .now").tap();
  await expect(player(page)).toBeVisible();
  await expect(row).toBeVisible();
  // Neither a key nor a screen reader gets there meanwhile.
  await expect(page.locator(".shell")).toHaveAttribute("inert");
  await settled(player(page));
  await pull(player(page).locator(".cover.big"), 200);
  await letGo();
  await expect(player(page)).toHaveCount(0);
  await expect(page).toHaveURL(/library\/liked$/);
  expect(await row.evaluate((it) => it.isTheSame)).toBe(true);
  expect(await page.evaluate(() => scrollY)).toBe(90);
  await expect(page.locator(".shell")).not.toHaveAttribute("inert");
  await context.close();
});

test("the way back from the queue leads through the player", async ({ browser }) => {
  const { context, page } = await withPlayer(browser);
  await player(page).getByRole("link", { name: "Queue" }).tap();
  await expect(page).toHaveURL(/\/queue$/);
  await expect(player(page)).toHaveCount(0);
  await page.goBack();
  await expect(player(page)).toBeVisible();
  await expect(behind(page).getByText("Slow Tram Home").first()).toBeVisible();
  await page.goBack();
  await expect(player(page)).toHaveCount(0);
  await expect(page).toHaveURL(/library\/liked$/);
  await context.close();
});

test("the player leads to the queue also when it is behind", async ({ browser }) => {
  const { context, page } = await phone(browser, "/queue");
  await page.locator(".mini .now").tap();
  await player(page).getByRole("link", { name: "Queue" }).tap();
  await expect(player(page)).toHaveCount(0);
  await expect(page).toHaveURL(/\/queue$/);
  await context.close();
});

test("the way back closes the player and its menu", async ({ browser }) => {
  const { context, page } = await withPlayer(browser);
  await player(page).getByRole("button", { name: "More for Paper Lanterns" }).tap();
  await expect(menu(page)).toBeVisible();
  await page.goBack();
  await expect(menu(page)).toHaveCount(0);
  await expect(player(page)).toHaveCount(0);
  await context.close();
});

test("the old address of the player still works", async ({ browser }) => {
  const { context, page } = await phone(browser, "/library/liked");
  await page.goto("/playing");
  await expect(player(page)).toBeVisible();
  await expect(behind(page).getByRole("heading", { includeHidden: true, name: "Hello, Alex" })).toBeVisible();
  await page.goBack();
  await expect(page).toHaveURL(/library\/liked$/);
  await context.close();
});

test("the player is pulled down to the page before", async ({ browser }) => {
  const { context, page, pull, letGo, rest } = await withPlayer(browser);
  const cover = player(page).locator(".cover.big");
  await pull(cover, 60);
  await expect.poll(() => top(player(page))).toBeCloseTo(GAP + 60, 0);
  await rest();
  await letGo();
  await expect.poll(() => top(player(page))).toBeCloseTo(GAP, 0);
  await expect(page).toHaveURL(/playing$/);
  await pull(cover, 300);
  await letGo();
  await expect(page).toHaveURL(/library\/liked$/);
  await expect(player(page)).toHaveCount(0);
  await context.close();
});

test("the player stays when a finger goes sideways or over a slider", async ({ browser }) => {
  const { context, page, pull, letGo } = await withPlayer(browser);
  await pull(player(page).locator(".cover.big"), 60, { dx: 150 });
  expect(await top(player(page))).toBeCloseTo(GAP, 0);
  await letGo();
  await pull(player(page).getByRole("slider", { name: "Position" }), 200);
  expect(await top(player(page))).toBeCloseTo(GAP, 0);
  await letGo();
  await expect(page).toHaveURL(/playing$/);
  await context.close();
});

test("a finger still moves the sliders of the player", async ({ browser }) => {
  const { context, page, sent, pull, letGo } = await withPlayer(browser);
  const last = (type) => sent.map(({ body }) => body?.action).findLast((action) => action?.type === type);
  for (const [name, type, value] of [
    ["Position", "seek", "position_ms"],
    ["Volume of Living Room", "set_volume", "volume"],
  ]) {
    const slider = player(page).getByRole("slider", { name });
    const before = Number(await slider.inputValue());
    await pull(slider, 10, { dx: 100 });
    await letGo();
    await expect.poll(() => last(type)?.[value]).toBeGreaterThan(before);
  }
  expect(await top(player(page))).toBeCloseTo(GAP, 0);
  await context.close();
});

test("another song does not take the player from the finger", async ({ browser }) => {
  const { context, page, tell, pull, letGo, rest } = await withPlayer(browser);
  await pull(player(page).locator(".cover.big"), 60);
  const { playback } = snapshot().outputs[0];
  tell({ event: "playback_changed", output: LIVING_ROOM, playback: { ...playback, item: songs[2] } });
  await expect(player(page).getByRole("heading", { name: songs[2].title, exact: true })).toBeVisible();
  await rest();
  await letGo();
  await expect.poll(() => top(player(page))).toBeCloseTo(GAP, 0);
  await context.close();
});

test("the player comes back when the browser has no page before it", async ({ browser }) => {
  const { context, page, pull, letGo } = await withPlayer(browser);
  await page.evaluate(() => (history.back = () => {}));
  await pull(player(page).locator(".cover.big"), 300);
  await letGo();
  await expect.poll(() => top(player(page))).toBeGreaterThan(500);
  await expect.poll(() => top(player(page))).toBeCloseTo(GAP, 0);
  await context.close();
});

test("a menu beside the pointer is not pulled", async ({ browser }) => {
  // With `hasTouch` it would have no pointer to be beside.
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  const page = await context.newPage();
  await household(page);
  await page.goto(`/playlist/${uri("playlist", 1).split(":").pop()}`);
  await page.getByRole("button", { name: `More for ${playlists[0].title}` }).click();
  const start = await top(panel(page));
  const box = await panel(page).locator(".about").boundingBox();
  const devtools = await context.newCDPSession(page);
  const touch = (type, touchPoints) => devtools.send("Input.dispatchTouchEvent", { type, touchPoints });
  await touch("touchStart", [{ x: box.x + 60, y: box.y + 20 }]);
  for (let step = 1; step <= 10; step++) await touch("touchMove", [{ x: box.x + 60, y: box.y + 20 + step * 20 }]);
  expect(await top(panel(page))).toBeCloseTo(start, 0);
  await touch("touchEnd", []);
  await expect(menu(page)).toBeVisible();
  await context.close();
});

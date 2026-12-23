// What fingers and slow answers do to sliders, switches and lists.
import { expect, test } from "@playwright/test";
import { household, snapshot, songs, uri } from "./household.js";

const STUDY = "sonos:RINCON_4";
const LIVING_ROOM = "sonos:RINCON_1";
const DESKTOP = { width: 1300, height: 800 };

const volumes = (sent) => sent.map(({ body }) => body?.action).filter((action) => action?.type === "set_volume");
const volume = (volume) => ({ event: "volume_changed", output: STUDY, volume, muted: false });

async function open(page, options) {
  const home = await household(page, options);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: /Hello/ })).toBeVisible();
  return home;
}

const settings = (page) => page.getByRole("link", { name: "Settings" }).first().click();

async function fingers(browser, path) {
  const context = await browser.newContext({
    viewport: { width: 390, height: 500 },
    hasTouch: true,
    isMobile: true,
    serviceWorkers: "block",
  });
  const page = await context.newPage();
  const home = await household(page);
  await page.goto(path);
  const slider = page.getByRole("main").getByRole("slider", { name: "Volume of Study" });
  await slider.scrollIntoViewIfNeeded();
  const box = await slider.boundingBox();
  const devtools = await context.newCDPSession(page);
  const touch = (type, x, y) =>
    devtools.send("Input.dispatchTouchEvent", { type, touchPoints: type === "touchEnd" ? [] : [{ x, y }] });
  const swipe = async (dx, dy) => {
    const [x, y] = [box.x + box.width * 0.6, box.y + box.height / 2];
    await touch("touchStart", x, y);
    for (let step = 1; step <= 10; step++) await touch("touchMove", x + (dx * step) / 10, y + (dy * step) / 10);
    await touch("touchEnd");
  };
  return { ...home, context, page, slider, swipe };
}

test("scrolling over a volume does not change it", async ({ browser }) => {
  const { context, page, sent, slider, swipe } = await fingers(browser, "/rooms");
  await swipe(0, -150);
  await page.waitForTimeout(300);
  expect(volumes(sent)).toEqual([]);
  await expect(slider).toHaveValue("18");
  await context.close();
});

test("a finger changes a volume with a swipe or a tap", async ({ browser }) => {
  const { context, page, sent, slider, swipe } = await fingers(browser, "/rooms");
  await swipe(60, 0);
  await expect.poll(() => volumes(sent).length).toBeGreaterThan(0);
  const swiped = Number(await slider.inputValue());
  expect(swiped).toBeGreaterThan(60);
  await expect.poll(() => volumes(sent).at(-1).volume).toBe(swiped);
  await slider.tap();
  await expect.poll(() => volumes(sent).at(-1).volume).toBeLessThan(55);
  await page.waitForTimeout(100);
  await context.close();
});

test("a slider that comes back to where it was is let go", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  const { tell } = await open(page);
  const slider = page.locator(".panel").getByRole("slider", { name: "Volume of Study" });
  const box = await slider.boundingBox();
  const [x, y] = [box.x + 7 + (box.width - 14) * 0.18, box.y + box.height / 2];
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + 60, y, { steps: 5 });
  await page.mouse.move(x, y, { steps: 5 });
  await page.mouse.up();
  await page.waitForTimeout(300);
  tell(volume(70));
  await expect(slider).toHaveValue("70");
});

test("a jump ends with its song", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  const { tell, sent } = await open(page);
  const slider = page.locator(".bar").getByRole("slider", { name: "Position" });
  const box = await slider.boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  const { playback } = snapshot().outputs[0];
  const tells = (output, more) => tell({ event: "playback_changed", output, playback: { ...playback, ...more } });
  tells(LIVING_ROOM, { item: songs[2] });
  await expect(page.locator(".bar .title")).toHaveText(songs[2].title);
  await page.mouse.up();
  tells(LIVING_ROOM, { status: "stopped", item: null });
  tells(STUDY, { item: songs[3] });
  await expect(page.locator(".bar .title")).toHaveText(songs[3].title);
  expect(sent.filter(({ body }) => body?.action?.type === "seek")).toEqual([]);
});

test("an open library stays after somebody logs in again", async ({ page }) => {
  const { tell } = await open(page);
  await page.getByRole("link", { name: "Library" }).first().click();
  const rows = page.getByRole("main").locator(".track");
  await expect(rows.first()).toBeVisible();
  const { profiles } = snapshot();
  profiles[0].login_until += 1000;
  tell({ event: "profiles_changed", profiles });
  await page.waitForTimeout(200);
  await expect(rows.first()).toBeVisible();
});

test("a limit that was refused is not shown", async ({ page }) => {
  await open(page, { refuse: (body) => (body?.change ? "no" : null) });
  await settings(page);
  const limit = page.getByRole("switch").first();
  await limit.click();
  await expect(page.locator(".toast")).toBeVisible();
  await expect(limit).not.toBeChecked();
});

test("a refused client ID can be corrected", async ({ page }) => {
  await open(page, { setup: { client_id: null }, refuse: (body) => (body?.change ? "no" : null) });
  await settings(page);
  const field = page.getByLabel("Client ID");
  await field.fill("0123");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.locator(".toast")).toBeVisible();
  await page.waitForTimeout(200);
  await expect(field).toHaveValue("0123");
});

test("copying says when the browser does not allow it", async ({ page }) => {
  await page.addInitScript(() => Object.defineProperty(Navigator.prototype, "clipboard", { get: () => undefined }));
  const errors = [];
  page.on("pageerror", ({ message }) => errors.push(message));
  await open(page, { setup: { client_id: null } });
  await settings(page);
  await page.getByRole("button", { name: "Copy" }).click();
  await expect(page.locator(".toast")).toContainText("cannot copy");
  expect(errors).toEqual([]);
});

test("a late answer about the last song does not hide the heart", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  const { tell } = await household(page);
  let first = true;
  await page.route("**/api/ask", async (route) => {
    const { query } = route.request().postDataJSON();
    if (query.ask !== "are_saved") return route.fallback();
    if (first) {
      first = false;
      await new Promise((done) => setTimeout(done, 1200));
    }
    return route.fallback();
  });
  await page.goto("/");
  await expect(page.locator(".bar .title")).toHaveText(songs[0].title);
  const { playback } = snapshot().outputs[0];
  tell({ event: "playback_changed", output: LIVING_ROOM, playback: { ...playback, item: { ...songs[2], uri: uri("track", 99) } } });
  const heart = page.locator(".bar").getByRole("button", { name: /liked songs/ });
  await expect(heart).toBeVisible();
  await page.waitForTimeout(1500);
  await expect(heart).toBeVisible();
});

test("a sheet keeps the focus and gives it back", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 390, height: 700 }, hasTouch: true, isMobile: true });
  const page = await context.newPage();
  await household(page);
  await page.goto("/library/liked");
  const more = page.getByRole("button", { name: "More for Slow Tram Home" });
  await more.focus();
  await page.keyboard.press("Enter");
  const sheet = page.getByRole("dialog");
  await expect(sheet.locator(":focus")).toHaveCount(1);
  for (let step = 0; step < 6; step++) await page.keyboard.press("Tab");
  expect(await page.evaluate(() => !document.activeElement.closest("main"))).toBe(true);
  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
  await expect(more).toBeFocused();
  await context.close();
});

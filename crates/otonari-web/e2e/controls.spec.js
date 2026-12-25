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

const panel = (page, room) => page.locator(".panel .window").filter({ has: page.getByRole("button", { name: room }) });
const over = async (ring) => Number((await ring.locator(".over").getAttribute("stroke-dasharray")).split(" ")[0]);

test("a ring moves on in every room that plays, also when another one is chosen", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  await page.addInitScript((output) => localStorage.setItem("otonari", JSON.stringify({ output })), STUDY);
  const { tell } = await open(page);
  const { playback } = snapshot().outputs[2];
  tell({ event: "playback_changed", output: "sonos:RINCON_3", playback: { ...playback, position_ms: 78_000 } });
  const living = panel(page, "Living Room").locator(".ring");
  const nursery = panel(page, "Kids' Bedroom").locator(".ring");
  await expect.poll(() => over(nursery)).toBeCloseTo(0.5, 2);
  const before = await over(living);
  expect(before).toBeGreaterThan(0.29);
  expect(before).toBeLessThan(0.35);
  await expect.poll(() => over(living)).toBeGreaterThan(before);
  expect(await over(nursery)).toBeCloseTo(0.5, 2);
  await expect(page.locator(".bar .ring")).toHaveCount(0);
});

test("a ring follows a jump, and is gone when nobody knows how long a song is", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  const { tell } = await open(page);
  const rings = [page.locator(".bar .ring"), panel(page, "Living Room").locator(".ring")];
  const box = await page.locator(".bar").getByRole("slider", { name: "Position" }).boundingBox();
  await page.mouse.move(box.x + box.width * 0.75, box.y + box.height / 2);
  await page.mouse.down();
  for (const ring of rings) await expect.poll(() => over(ring)).toBeCloseTo(0.75, 1);
  await page.mouse.up();
  const { playback } = snapshot().outputs[0];
  const radio = { ...playback, item: { ...songs[0], duration_ms: null } };
  tell({ event: "playback_changed", output: LIVING_ROOM, playback: radio });
  for (const ring of rings) await expect(ring).toHaveCount(0);
});

test("a finger may hit the ring instead of the button", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  const { sent, tell } = await open(page);
  const living = panel(page, "Living Room");
  const { playback } = snapshot().outputs[0];
  for (const duration_ms of [songs[0].duration_ms, null]) {
    tell({ event: "playback_changed", output: LIVING_ROOM, playback: { ...playback, item: { ...songs[0], duration_ms } } });
    await expect(living.locator(".ring")).toHaveCount(duration_ms ? 1 : 0);
    const box = await living.getByRole("button", { name: "Pause" }).boundingBox();
    sent.length = 0;
    await page.mouse.click(box.x - 1, box.y + box.height / 2);
    await expect.poll(() => sent.map(({ body }) => body?.action?.type)).toContain("pause");
  }
  await expect(living.locator(".choose")).toHaveAttribute("aria-pressed", "false");
});

test("bars move only where something plays, and not for somebody who wants less motion", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  await open(page);
  await expect(page.locator(".panel .bars")).toHaveCount(1);
  const bars = panel(page, "Living Room").locator(".bars i");
  await expect(bars).toHaveCount(4);
  const moving = () => bars.evaluateAll((all) => all.filter((bar) => bar.getAnimations().length > 0).length);
  expect(await moving()).toBe(4);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await expect.poll(moving).toBe(0);
});

test("bars stand still for whoever turns them off, also after a reload", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  await open(page);
  const bars = panel(page, "Living Room").locator(".bars i");
  const moving = () => bars.evaluateAll((all) => all.filter((bar) => bar.getAnimations().length > 0).length);
  await settings(page);
  const moves = page.getByRole("switch", { name: "Moving bars while a room plays" });
  await expect(moves).toBeChecked();
  await moves.click();
  await expect.poll(moving).toBe(0);
  await page.reload();
  await expect(moves).not.toBeChecked();
  await expect(bars).toHaveCount(4);
  expect(await moving()).toBe(0);
  await moves.click();
  await expect.poll(moving).toBe(4);
});

test("only a title that does not fit moves past, without a jump", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const { tell } = await household(page);
  await page.goto("/playing");
  const heading = page.locator(".playing h1");
  const moving = () => heading.evaluate((title) => title.getAnimations({ subtree: true }).length);
  const play = (item) =>
    tell({ event: "playback_changed", output: LIVING_ROOM, playback: { ...snapshot().outputs[0].playback, item } });
  await expect(heading).toHaveText(songs[0].title);
  expect(await moving()).toBe(0);

  play(songs[6]);
  await expect.poll(moving).toBe(1);
  await expect(page.getByRole("heading", { name: songs[6].title, exact: true })).toBeVisible();
  const [start, end] = await heading.evaluate((title) => {
    const [animation] = title.getAnimations({ subtree: true });
    const [first, second] = title.querySelectorAll(".run > span");
    animation.pause();
    animation.currentTime = 0;
    const start = first.getBoundingClientRect().left;
    animation.currentTime = animation.effect.getComputedTiming().duration - 0.01;
    return [start, second.getBoundingClientRect().left];
  });
  expect(end).toBeCloseTo(start, 0);

  play(songs[1]);
  await expect(heading).toHaveText(songs[1].title);
  await expect.poll(moving).toBe(0);
});

test("a title stops moving when the screen gets wide enough", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const first = snapshot();
  first.outputs[0].playback.item = { ...songs[0], title: "A Title That Is a Bit Too Long" };
  await household(page, { first });
  await page.goto("/playing");
  const moving = () => page.locator(".playing h1").evaluate((title) => title.getAnimations({ subtree: true }).length);
  await expect.poll(moving).toBe(1);
  await page.setViewportSize({ width: 820, height: 1180 });
  await expect.poll(moving).toBe(0);
  await page.setViewportSize({ width: 390, height: 844 });
  await expect.poll(moving).toBe(1);
});

test("a long title is cut off for somebody who wants less motion", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  const first = snapshot();
  first.outputs[0].playback.item = songs[6];
  await household(page, { first });
  await page.goto("/playing");
  const heading = page.locator(".playing h1");
  await expect(heading.locator(".run > span")).toHaveCount(2);
  await expect(heading.locator(".run > span").last()).toBeHidden();
  await expect(heading).toHaveCSS("text-overflow", "ellipsis");
  expect(await heading.evaluate((title) => title.getAnimations({ subtree: true }).length)).toBe(0);
});

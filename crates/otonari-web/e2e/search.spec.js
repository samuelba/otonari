// Earlier searches: when they are kept, and how they are offered.
import { expect, test } from "@playwright/test";
import { household, snapshot } from "./household.js";

const start = async (page, searches = {}, more = {}) => {
  const home = await household(page, { first: { ...snapshot(), searches }, ...more });
  await page.goto("/search");
  const field = page.getByRole("searchbox");
  await expect(field).toBeFocused();
  return { ...home, field, earlier: page.getByRole("list", { name: "Earlier searches" }) };
};

test("a search is kept when the field is left", async ({ page }) => {
  const { field, earlier, searches } = await start(page, { alex: ["fox"] });
  await field.pressSequentially("tram", { delay: 40 });
  await expect(page.getByRole("heading", { name: "Songs" })).toBeVisible();
  expect(searches()).toEqual({ alex: ["fox"] });
  await page.getByRole("heading", { name: "Songs" }).click();
  await expect(field).not.toBeFocused();
  await expect.poll(searches).toEqual({ alex: ["tram", "fox"] });

  await field.fill("f");
  await page.keyboard.press("ArrowDown");
  await expect(earlier.getByRole("button", { name: "fox", exact: true })).toBeFocused();
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await expect(field).toBeFocused();
  await expect.poll(searches).toEqual({ alex: ["tram"] });
});

test("a search belongs to whom the library was shown of", async ({ page }) => {
  const { field, searches } = await start(page);
  await field.fill("tram");
  await page.getByRole("button", { name: "Kids", exact: true }).click();
  await expect.poll(searches).toEqual({ alex: ["tram"] });
});

test("another window does not end a search", async ({ page }) => {
  const { field, searches } = await start(page);
  await field.fill("tra");
  await page.evaluate(() => {
    document.hasFocus = () => false;
    document.activeElement.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    delete document.hasFocus;
  });
  expect(searches()).toEqual({});
  await field.blur();
  await expect.poll(searches).toEqual({ alex: ["tra"] });
});

test("a search is kept once it led somewhere", async ({ page }) => {
  const { field, earlier, searches } = await start(page);
  await expect(earlier).toHaveCount(0);
  await field.pressSequentially("tram", { delay: 40 });
  await expect(page.getByRole("heading", { name: "Songs" })).toBeVisible();
  expect(searches()).toEqual({});
  await page.getByRole("link", { name: /Sunday Slow/ }).click();
  await expect(page.getByRole("heading", { name: "Sunday Slow" })).toBeVisible();
  await expect.poll(searches).toEqual({ alex: ["tram"] });

  await page.reload();
  await page.goto("/search");
  await expect(earlier.getByRole("button", { name: "tram", exact: true })).toBeVisible();
  await field.fill("harbour");
  await field.press("Enter");
  await expect(field).not.toBeFocused();
  await expect.poll(searches).toEqual({ alex: ["harbour", "tram"] });
});

test("an earlier search is one press away", async ({ page }) => {
  const { field, earlier } = await start(page, { alex: ["nothing", "night rain", "tram"], kids: ["fox"] });
  await expect(earlier.getByRole("listitem")).toHaveText(["nothing", "night rain", "tram"]);
  await field.fill("ra");
  await expect(earlier.getByRole("listitem")).toHaveText(["night rain"]);
  await field.fill("");
  await earlier.getByRole("button", { name: "nothing", exact: true }).click();
  await expect(field).toHaveValue("nothing");
  await expect(page.getByText("Nothing found for “nothing”.")).toBeVisible();
  await expect(earlier).toBeHidden();
});

test("earlier searches work with the keyboard and can be forgotten", async ({ page }) => {
  const { field, earlier, searches } = await start(page, { alex: ["rain", "tram", "fox"] });
  await field.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await expect(earlier.getByRole("button", { name: "tram", exact: true })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(field).toHaveValue("tram");
  await expect.poll(searches).toEqual({ alex: ["tram", "rain", "fox"] });

  await field.fill("");
  await earlier.getByRole("button", { name: "Forget “rain”" }).click();
  await expect(earlier.getByRole("listitem")).toHaveText(["tram", "fox"]);
  await expect(field).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(earlier).toBeHidden();
});

test("fingers can choose an earlier search", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
  const page = await context.newPage();
  const { field, earlier } = await start(page, { alex: ["rain", "A search with a name that is much too long for any phone there is"] });
  const wide = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
  expect(wide).toBeLessThanOrEqual(0);
  await earlier.getByRole("button", { name: "rain", exact: true }).tap();
  await expect(field).toHaveValue("rain");
  await expect(page.getByRole("heading", { name: "Songs" })).toBeVisible();
  await context.close();
});

test("a search on another device is offered at once", async ({ page }) => {
  const { earlier, tell } = await start(page, { alex: ["rain"] });
  await expect(earlier.getByRole("listitem")).toHaveText(["rain"]);
  tell({ event: "searches_changed", searches: { alex: ["fox", "rain"], kids: ["tram"] } });
  await expect(earlier.getByRole("listitem")).toHaveText(["fox", "rain"]);
});

test("a search that cannot be forgotten stays", async ({ page }) => {
  const refuse = (body) => body.kept === false && "The disk is full";
  const { earlier } = await start(page, { alex: ["rain"] }, { refuse });
  await earlier.getByRole("button", { name: "Forget “rain”" }).click();
  await expect(page.getByText("The disk is full")).toBeVisible();
  await expect(earlier.getByRole("listitem")).toHaveText(["rain"]);
});

test("nothing is asked for when a search is known already", async ({ page }) => {
  const { field, sent } = await start(page, { alex: ["rain"] });
  await field.fill("rain");
  await page.getByRole("link", { name: /Sunday Slow/ }).click();
  await expect(page.getByRole("heading", { name: "Sunday Slow" })).toBeVisible();
  expect(sent.filter(({ path }) => path === "/api/searches")).toEqual([]);
});

test("the browser keeps no searches", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("otonari", '{"welcomed":true,"searches":{"alex":["old"]}}'));
  await start(page, { alex: ["rain"] });
  const prefs = await page.evaluate(() => JSON.parse(localStorage.getItem("otonari")));
  expect(prefs.welcomed).toBe(true);
  expect(prefs).not.toHaveProperty("searches");
});

// Draws the pictures of the web app for the README, with a household that does not exist:
//   node screenshots.js <address of a server> <folder>
import { chromium } from "@playwright/test";
import { household } from "./household.js";

const [address, folder] = process.argv.slice(2);
const browser = await chromium.launch();
for (const [name, path, colorScheme] of [
  ["phone-home", "/", "dark"],
  ["phone-playing", "/playing", "dark"],
  ["phone-rooms", "/rooms", "light"],
]) {
  const context = await browser.newContext({
    ...{ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true },
    colorScheme,
    serviceWorkers: "block",
  });
  const page = await context.newPage();
  await household(page);
  await page.addInitScript(() => localStorage.setItem("otonari", '{"output":"sonos:RINCON_1"}'));
  await page.goto(address + path);
  await page.getByText("Paper Lanterns").first().waitFor();
  await page.waitForLoadState("networkidle");
  await page.screenshot({ path: `${folder}/${name}.png`, animations: "disabled" });
}
await browser.close();

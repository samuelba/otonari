// Against the real server: the password, and what the browser is allowed to do.
import { expect, test } from "@playwright/test";

// They share the server's people.
test.describe.configure({ mode: "serial" });

// Every test comes from its own address, so that they do not lock each other out.
const from = (address) => ({ "X-Forwarded-For": address });

const problems = (page) => {
  const found = [];
  page.on("pageerror", (error) => found.push(error.message));
  page.on("console", (message) => {
    if (message.type() === "error" && !message.text().includes("status of 4")) found.push(message.text());
  });
  return found;
};

test("the password opens the app until somebody logs out", async ({ page }) => {
  await page.setExtraHTTPHeaders(from("192.0.2.1"));
  const found = problems(page);
  await page.goto("/rooms");
  const field = page.getByLabel("Password");
  await expect(field).toBeFocused();
  await field.fill("wrong");
  await field.press("Enter");
  await expect(page.getByRole("alert")).toHaveText("That is not the password");
  await field.fill("correct horse");
  await page.getByRole("button", { name: "Open" }).click();
  await expect(page.getByRole("heading", { name: "Welcome to Otonari" })).toBeVisible();
  await page.getByRole("button", { name: "Only control my rooms" }).click();
  await expect(page.getByRole("heading", { name: "Rooms" }).first()).toBeVisible();
  await expect(page).toHaveURL(/\/rooms$/);

  await page.reload();
  await expect(page.getByRole("heading", { name: "Rooms" }).first()).toBeVisible();
  await page.goto("/settings");
  await page.getByRole("button", { name: "Log out of this browser" }).click();
  await expect(page.getByLabel("Password")).toBeVisible();
  expect(await page.request.get("/api/setup").then((answer) => answer.status())).toBe(401);
  expect(found).toEqual([]);
});

test("guessing is slowed down", async ({ page }) => {
  await page.setExtraHTTPHeaders(from("192.0.2.2"));
  await page.goto("/");
  const field = page.getByLabel("Password");
  const alert = page.getByRole("alert");
  for (let guess = 0; guess < 5; guess++) {
    await field.fill(`guess ${guess}`);
    const answer = page.waitForResponse("**/api/login");
    await field.press("Enter");
    expect((await answer).status()).toBe(401);
    await expect(page.getByRole("button", { name: "Open" })).toBeEnabled();
  }
  await field.fill("correct horse");
  await field.press("Enter");
  await expect(alert).toHaveText("Too many wrong passwords. Try again in 5 min.");
});

test("people can be added, limited and removed", async ({ page }) => {
  await page.setExtraHTTPHeaders(from("192.0.2.3"));
  const found = problems(page);
  await page.addInitScript(() => localStorage.setItem("otonari", '{"welcomed":true}'));
  await page.goto("/settings");
  await page.getByLabel("Password").fill("correct horse");
  await page.getByRole("button", { name: "Open" }).click();
  await page.getByLabel("Name", { exact: true }).fill("Robin");
  await page.getByRole("button", { name: "Add", exact: true }).click();
  const robin = page.locator(".person", { hasText: "Robin" });
  await expect(robin).toContainText("Not logged in to Spotify");
  await expect(page.getByLabel("Name", { exact: true })).toHaveValue("");
  await robin.getByRole("switch", { name: "Volume limit" }).click();
  await expect(robin.getByRole("slider")).toHaveValue("40");
  await robin.getByRole("slider").fill("25");
  await expect(robin.locator(".number")).toHaveText("25");
  await page.reload();
  await expect(robin.getByRole("slider")).toHaveValue("25");
  await robin.getByRole("button", { name: "Remove" }).click();
  await robin.getByRole("button", { name: "Remove" }).click();
  await expect(robin).toHaveCount(0);
  expect(found).toEqual([]);
});

test("an agent gets in with a key until it is turned off", async ({ page, request, baseURL }) => {
  await page.setExtraHTTPHeaders(from("192.0.2.4"));
  const found = problems(page);
  await page.addInitScript(() => localStorage.setItem("otonari", '{"welcomed":true}'));
  await page.goto("/settings");
  await page.getByLabel("Password").fill("correct horse");
  await page.getByRole("button", { name: "Open" }).click();
  const agent = page.locator("section", { has: page.getByRole("heading", { name: "AI agent" }) });
  await expect(agent).toContainText("Spotify could block your client ID");
  const knock = async (key) => {
    const answer = await request.post("/mcp", {
      headers: { Authorization: `Bearer ${key}`, Accept: "application/json, text/event-stream" },
      data: { jsonrpc: "2.0", id: 1, method: "tools/list" },
    });
    return answer.status();
  };
  expect(await knock("guess")).toBe(404);
  const command = async () => {
    const text = await agent.locator("code").textContent();
    expect(text).toContain(`--transport http otonari ${new URL("/mcp", baseURL)} --header`);
    return text.match(/Bearer ([0-9a-f]{64})"$/)[1];
  };
  await agent.getByRole("button", { name: "Turn on" }).click();
  await expect(agent.locator("code")).toBeVisible();
  const old = await command();
  expect(await knock(old)).toBe(200);
  await agent.getByRole("button", { name: "New key" }).click();
  await expect(agent.locator("code")).not.toContainText(old);
  const key = await command();
  expect([await knock(old), await knock(key)]).toEqual([401, 200]);
  await page.reload();
  await expect(agent).toContainText("On. A new key ends the old one.");
  await expect(agent.locator("code")).toHaveCount(0);
  await agent.getByRole("button", { name: "Turn off" }).click();
  await expect(agent.getByRole("button", { name: "Turn on" })).toBeVisible();
  expect(await knock(key)).toBe(404);
  expect(found).toEqual([]);
});

test.describe("installed", () => {
  test.use({ serviceWorkers: "allow" });

  test("the app opens without the server and says so", async ({ page, context }) => {
    await page.setExtraHTTPHeaders(from("192.0.2.4"));
    await page.goto("/");
    await expect(page.getByLabel("Password")).toBeVisible();
    await page.evaluate(() => navigator.serviceWorker.ready);
    // The worker sees everything from the second visit on.
    await page.reload();
    await expect(page.getByLabel("Password")).toBeVisible();
    // Other addresses do not take the place of the app.
    for (const path of ["/icon-192.png", "/api/health"]) await page.goto(path);
    await page.goto("/");
    await expect(page.getByLabel("Password")).toBeVisible();
    for (const path of ["/icon-192.png", "/api/health"]) await page.goto(path);
    const kept = await page.evaluate(async () => {
      const keys = await (await caches.open("otonari")).keys();
      return keys.map(({ url }) => new URL(url).pathname).sort();
    });
    expect(kept.filter((path) => path.startsWith("/api"))).toEqual([]);
    expect(kept.length).toBeGreaterThan(3);
    await context.setOffline(true);
    await page.goto("/rooms");
    await expect(page.getByRole("heading", { name: "Otonari does not answer" })).toBeVisible();
    await context.setOffline(false);
    await page.getByRole("button", { name: "Try again" }).click();
    await expect(page.getByLabel("Password")).toBeVisible();
  });
});

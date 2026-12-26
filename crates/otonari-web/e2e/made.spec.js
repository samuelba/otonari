// Mixes and moods, which Otonari puts together itself.
import { expect, test } from "@playwright/test";
import { artists, household, songs } from "./household.js";

const asked = (page) => {
  const queries = [];
  page.on("request", (request) => {
    if (request.url().endsWith("/api/ask")) queries.push(request.postDataJSON().query);
  });
  return queries;
};

test("a mix is opened, played and kept as a playlist", async ({ page }) => {
  const { sent } = await household(page);
  const queries = asked(page);
  await page.goto("/");
  await page.getByRole("link", { name: /Past year/ }).click();
  await expect(page.getByRole("heading", { name: "Past year" })).toBeVisible();
  expect(queries).toContainEqual({ ask: "top_tracks", period: "year" });
  await page.getByRole("button", { name: "Save as a playlist" }).click();
  await expect(page.getByText("Made the playlist “Top mix: Past year”")).toBeVisible();
  const media = songs.map(({ uri }) => uri).filter(Boolean);
  const [{ body }] = sent.filter(({ path }) => path === "/api/edit-playlists");
  expect(body.edit).toEqual({ type: "create", name: "Top mix: Past year", media });

  await page.getByRole("complementary", { name: "Rooms" }).getByRole("button", { name: /Study/ }).first().click();
  await page.getByRole("main").getByRole("button", { name: "Play", exact: true }).click();
  const plays = () => sent.filter(({ body }) => body?.action?.type === "play").map(({ body }) => body.action.media);
  await expect.poll(plays).toEqual([media]);
});

test("a song leads to its station", async ({ page }) => {
  await household(page);
  const queries = asked(page);
  await page.goto("/library/liked");
  await page.getByRole("main").getByText("Slow Tram Home").first().click({ button: "right" });
  await page.getByRole("dialog").getByRole("button", { name: "Show its station" }).click();
  await expect(page.getByRole("heading", { name: "Slow Tram Home" })).toBeVisible();
  await expect(page.getByRole("main").getByText("Rain on the Awning")).toBeVisible();
  expect(queries).toContainEqual({ ask: "station", of: songs[1].uri });
  await page.getByRole("button", { name: "Back" }).click();
  await expect(page).toHaveURL(/liked$/);
});

test("a station plays without being opened", async ({ page }) => {
  const { sent } = await household(page);
  await page.goto("/");
  await page.getByRole("complementary", { name: "Rooms" }).getByRole("button", { name: /Study/ }).first().click();
  const tile = page.locator("section", { hasText: "Stations" }).locator(".tile", { hasText: "Slow Tram Home" });
  await tile.hover();
  await tile.getByRole("button", { name: "Play" }).click();
  await expect(page.getByText("Looking for songs…")).toBeVisible();
  const plays = () => sent.filter(({ body }) => body?.action?.type === "play").map(({ body }) => body.action.media);
  const media = [songs[1], ...songs.slice(3)].map(({ uri }) => uri).filter(Boolean);
  await expect.poll(plays).toEqual([media]);
});

test("a station has its name before it is made", async ({ page }) => {
  await household(page);
  await page.route("**/api/ask", (route) =>
    route.request().postDataJSON().query.ask === "station"
      ? route.fulfill({ status: 502, json: { error: "too few playlists" } })
      : route.fallback(),
  );
  await page.goto("/");
  await page.locator("section", { hasText: "Stations" }).getByRole("link", { name: /Slow Tram Home/ }).click();
  await expect(page.getByRole("heading", { name: "Slow Tram Home" })).toBeVisible();
  await expect(page.getByRole("main").getByText("too few playlists")).toBeVisible();
});

test("a station from a link is only kept once its name is known", async ({ page }) => {
  await household(page);
  let answer;
  const wait = new Promise((resolve) => (answer = resolve));
  await page.route("**/api/ask", async (route) => {
    if (route.request().postDataJSON().query.ask === "search") await wait;
    return route.fallback();
  });
  await page.goto(`/station/artist/${artists[0].uri.split(":")[2]}`);
  const keep = page.getByRole("button", { name: "Save as a playlist" });
  await expect(keep).toBeDisabled();
  await expect(page.getByRole("heading", { name: "Station", exact: true })).toBeVisible();
  answer();
  await expect(page.getByRole("heading", { name: artists[0].title })).toBeVisible();
  await expect(keep).toBeEnabled();
});

test("a mood shows playlists, each once", async ({ page }) => {
  await household(page);
  const queries = asked(page);
  await page.goto("/");
  await page.getByRole("navigation", { name: "Moods" }).getByRole("link", { name: "Road trip" }).click();
  await expect(page).toHaveURL(/mood\/road_trip$/);
  await expect.poll(() => queries).toContainEqual({ ask: "mood", mood: "road_trip", offset: 10 });
  await expect(page.getByRole("main").getByRole("link", { name: /The Last One/ })).toBeVisible();
  await expect(page.getByRole("main").getByRole("link", { name: /Sunday Slow/ })).toHaveCount(1);
  await expect(page.getByRole("main").getByRole("button", { name: "Save as a playlist" })).toHaveCount(0);
});

test("a mood leads to the others, and back leaves them all", async ({ page }) => {
  await household(page);
  const queries = asked(page);
  await page.goto("/");
  const moods = page.getByRole("navigation", { name: "Moods" });
  await moods.getByRole("link", { name: "Chill" }).click();
  for (const [name, mood] of [["Party", "party"], ["Road trip", "road_trip"]]) {
    await moods.getByRole("link", { name }).click();
    await expect(page).toHaveURL(new RegExp(`mood/${mood}$`));
    await expect(page.getByRole("heading", { name })).toBeVisible();
    await expect(moods.locator("[aria-current=page]")).toHaveText([name]);
    await expect.poll(() => queries).toContainEqual({ ask: "mood", mood, offset: 0 });
  }
  await page.getByRole("button", { name: "Back" }).click();
  await expect(page.getByRole("heading", { name: "Jump back in" })).toBeVisible();
});

test("what does not exist is not found", async ({ page }) => {
  await household(page);
  for (const path of ["/mood/hangry", "/station/playlist/0000000000000000000001", "/station/track"]) {
    await page.goto(path);
    await expect(page.getByText("There is nothing here")).toBeVisible();
  }
});

test("the first page says once that Spotify takes a break", async ({ page }) => {
  await household(page);
  const error = "Spotify is taking a break, back in 43 min";
  let refused = ["playlists", "recent_tracks", "top_artists"];
  await page.route("**/api/ask", (route) =>
    refused.includes(route.request().postDataJSON().query.ask)
      ? route.fulfill({ status: 502, json: { error } })
      : route.fallback(),
  );
  await page.goto("/");
  const main = page.getByRole("main");
  await expect(main.getByRole("heading", { name: "Played the most" })).toBeVisible();
  await expect(main.getByRole("alert")).toHaveCount(1);
  await expect(main.getByRole("alert")).toContainText(error);
  await expect(main.getByRole("heading", { name: "Favourite artists" })).toHaveCount(0);
  refused = [];
  await main.getByRole("button", { name: "Try again" }).click();
  await expect(main.getByRole("heading", { name: "Favourite artists" })).toBeVisible();
  await expect(main.getByRole("alert")).toHaveCount(0);
});

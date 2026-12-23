import { defineConfig } from "@playwright/test";

// Both have to be built before, see docs/server.md.
const target = new URL("../../../target/", import.meta.url).pathname;
const server = process.env.OTONARI_SERVER ?? `${target}debug/otonari-server`;
const web = process.env.OTONARI_WEB ?? `${target}web`;
const port = 4799;

export default defineConfig({
  testDir: ".",
  fullyParallel: true,
  timeout: 20_000,
  expect: { timeout: 5_000 },
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  reporter: process.env.CI ? "github" : "line",
  outputDir: process.env.OTONARI_RESULTS ?? `${target}e2e`,
  use: { baseURL: `http://127.0.0.1:${port}`, serviceWorkers: "block", locale: "en-GB" },
  webServer: {
    command: `OTONARI_DATA=$(mktemp -d) exec ${server}`,
    url: `http://127.0.0.1:${port}/api/health`,
    env: {
      OTONARI_LISTEN: `127.0.0.1:${port}`,
      OTONARI_PUBLIC_URL: `http://127.0.0.1:${port}`,
      OTONARI_PASSWORD: "correct horse",
      OTONARI_WEB: web,
      // Nobody answers there, and nobody searches the network either.
      OTONARI_SONOS_HOST: "127.0.0.1:9",
      // Lets a test pretend to come from elsewhere.
      OTONARI_TRUST_PROXY: "true",
    },
  },
});

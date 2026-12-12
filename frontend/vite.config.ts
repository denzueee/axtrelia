import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

import { contentSecurityPolicy } from "./build/csp.ts";
import { designTokens } from "./build/tokens.ts";

// The API is served from the same origin as the app, so no cross-origin rules are needed.
// In development and preview, Vite forwards to the local control-api.
const api = process.env.API_URL ?? "http://127.0.0.1:20080";
const server = {
  host: "127.0.0.1",
  port: 20081,
  strictPort: true,
  // `/runtime` is what edge runtimes call; they reach this installation at the same address.
  proxy: { "/api": api, "/runtime": api },
};

export default defineConfig({
  plugins: [react(), designTokens(), contentSecurityPolicy()],
  server,
  preview: server,
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.{ts,tsx}", "build/**/*.test.ts"],
    restoreMocks: true,
  },
});

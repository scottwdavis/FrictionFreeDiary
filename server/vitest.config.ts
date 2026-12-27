import { cloudflareTest } from "@cloudflare/vitest-plugin";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [
    cloudflareTest({
      wrangler: { configPath: "./wrangler.jsonc" },
      miniflare: {
        bindings: { OWNER_KEY: "test-owner-key-0123456789-abcdefghijkl", SAMPLE_DATA: "false" },
      },
    }),
  ],
});

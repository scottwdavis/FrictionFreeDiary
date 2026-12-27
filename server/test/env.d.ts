import type { Env as DiaryEnv } from "../src/env";

declare global {
  namespace Cloudflare {
    interface Env extends DiaryEnv {}
  }
}

// Cloudflare Workers entry (module syntax). Any host that speaks
// `fetch(request, env, ctx)` can use createApp() from ./app.ts the same way.

import { createApp } from './app.ts';
import type { Env, ExecutionContextLike } from './types.ts';

const app = createApp();

export default {
  fetch(request: Request, env: Env, ctx: ExecutionContextLike): Promise<Response> {
    return app.fetch(request, env, ctx);
  },
};

import type { Plugin } from "vite";

/**
 * Adds a content security policy to the built page: scripts only from the app itself. The
 * development server injects inline scripts, so it is left out there.
 */
export function contentSecurityPolicy(): Plugin {
  return {
    name: "content-security-policy",
    apply: "build",
    transformIndexHtml: () => [
      {
        tag: "meta",
        attrs: {
          "http-equiv": "Content-Security-Policy",
          content: "script-src 'self'; object-src 'none'; base-uri 'self'",
        },
        injectTo: "head-prepend",
      },
    ],
  };
}

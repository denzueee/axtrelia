/** Sign-in with the organization's identity provider: authorization code flow with PKCE. */
import { UserManager } from "oidc-client-ts";

import type { Config } from "./config.ts";

export interface Auth {
  token(): Promise<string | null>;
  signIn(returnTo: string): Promise<void>;
  /** Finishes the redirect from the provider and says where the user was going. */
  completeSignIn(): Promise<string>;
  signOut(): Promise<void>;
}

/**
 * Only a path of this app is followed after sign-in, never another site, whatever the state
 * that came back says.
 */
export function safeReturnTo(state: unknown): string {
  if (typeof state !== "string" || !/^\/(?![/\\])/.test(state)) return "/";
  return /^\/(sign-in|callback)\b/.test(state) ? "/" : state;
}

export function createAuth(config: Config, origin: string = window.location.origin): Auth {
  const manager = new UserManager({
    authority: config.issuer,
    client_id: config.clientId,
    redirect_uri: `${origin}/callback`,
    post_logout_redirect_uri: `${origin}/`,
    scope: "openid",
    // No silent renewal: it needs a refresh token or a hidden frame, neither of which is set up.
    // An expired token sends the user through sign-in again, which the provider's session
    // makes instant, and the page they were on is restored.
    automaticSilentRenew: false,
  });
  // The code from the provider works once, so finishing is started once per page load.
  let finishing: Promise<string> | undefined;

  return {
    async token() {
      let user = await manager.getUser();
      if (user?.expired) {
        user = user.refresh_token ? await manager.signinSilent().catch(() => null) : null;
      }
      return user?.access_token ?? null;
    },
    signIn: (returnTo) => manager.signinRedirect({ state: safeReturnTo(returnTo) }),
    completeSignIn() {
      finishing ??= manager.signinRedirectCallback().then((user) => safeReturnTo(user.state));
      return finishing;
    },
    async signOut() {
      await manager.signoutRedirect();
    },
  };
}

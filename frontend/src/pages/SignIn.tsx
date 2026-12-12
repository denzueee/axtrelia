import { useEffect, useState } from "react";
import { Link, useNavigate, useSearchParams } from "react-router";

import { ErrorNotice, Loading, Logo } from "../components/ui.tsx";
import { useServices } from "../services.ts";

export function SignIn() {
  const { auth } = useServices();
  const [params] = useSearchParams();
  const [error, setError] = useState<unknown>();
  const signIn = () => auth.signIn(params.get("to") ?? "/").catch(setError);

  return (
    <div className="split">
      <aside className="brand">
        <Logo />
        <div>
          <p className="headline">Plant and office, on one page.</p>
          <p>See what is connected, what it is doing and who changed it.</p>
        </div>
        <p className="small">Early development.</p>
      </aside>
      <main>
        <h1>Welcome</h1>
        <p>Sign in with your organization&apos;s account.</p>
        {error !== undefined && <ErrorNotice error={error} />}
        <button type="button" className="button button-primary button-big" onClick={signIn}>
          Continue to sign in
        </button>
        <p className="help">
          Axtrelia never sees your password. Your identity provider asks for it.
        </p>
      </main>
    </div>
  );
}

/** Where the identity provider sends the browser back to. */
export function Callback() {
  const { auth } = useServices();
  const navigate = useNavigate();
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    auth.completeSignIn().then(
      (to) => navigate(to, { replace: true }),
      () => setFailed(true),
    );
  }, [auth, navigate]);

  if (!failed) return <Loading label="Signing you in" />;
  return (
    <main className="alone">
      <h1>Sign-in did not finish</h1>
      <p>The answer from your identity provider could not be used.</p>
      <Link to="/sign-in">Try again</Link>
    </main>
  );
}

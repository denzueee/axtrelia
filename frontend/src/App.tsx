import { useEffect, useState } from "react";
import { Link, Navigate, Outlet, Route, Routes, useLocation } from "react-router";

import { Shell } from "./components/Shell.tsx";
import { Loading } from "./components/ui.tsx";
import { ConnectionForm } from "./pages/ConnectionForm.tsx";
import { Connections } from "./pages/Connections.tsx";
import { Enter } from "./pages/Enter.tsx";
import { Callback, SignIn } from "./pages/SignIn.tsx";
import { Welcome } from "./pages/Welcome.tsx";
import { useServices } from "./services.ts";

/**
 * Keeps the screens behind sign-in. This is convenience only: the server checks every request
 * whatever the browser shows.
 */
function SignedIn() {
  const { auth } = useServices();
  const location = useLocation();
  const [token, setToken] = useState<string | null>();

  useEffect(() => {
    auth.token().then(setToken, () => setToken(null));
  }, [auth]);

  if (token === undefined) return <Loading label="Checking your sign-in" />;
  if (token === null) {
    const to = encodeURIComponent(location.pathname);
    return <Navigate to={`/sign-in?to=${to}`} replace />;
  }
  return <Outlet />;
}

export function App() {
  return (
    <Routes>
      <Route path="/sign-in" element={<SignIn />} />
      <Route path="/callback" element={<Callback />} />
      <Route element={<SignedIn />}>
        <Route path="/" element={<Enter />} />
        <Route path="/welcome" element={<Welcome />} />
        <Route path="/o/:org" element={<Enter />} />
        <Route path="/o/:org/p/:project" element={<Enter />} />
        <Route path="/o/:org/p/:project/e/:env" element={<Shell />}>
          <Route path="connections" element={<Connections />} />
          <Route path="connections/new" element={<ConnectionForm />} />
          <Route path="connections/:connection" element={<ConnectionForm />} />
        </Route>
      </Route>
      <Route
        path="*"
        element={
          <main className="alone">
            <h1>Not found</h1>
            <Link to="/">Go to your projects</Link>
          </main>
        }
      />
    </Routes>
  );
}

import { QueryClientProvider } from "@tanstack/react-query";
import { render } from "@testing-library/react";
import { useEffect, type ReactNode } from "react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router";
import { App, makeQueryClient } from "../app/App";
import { LeavePrompt } from "../components/ui";

function testClient() {
  const qc = makeQueryClient();
  qc.setDefaultOptions({ queries: { retry: false, staleTime: 0, gcTime: Infinity } });
  return qc;
}

/** The whole app (auth gate, shell, routes) at `path`. */
export function renderApp(path = "/") {
  return render(
    <MemoryRouter initialEntries={[path]}>
      <App queryClient={testClient()} />
    </MemoryRouter>,
  );
}

let lastLocation = "";

function LocationSpy() {
  const loc = useLocation();
  useEffect(() => {
    lastLocation = `${loc.pathname}${loc.search}`;
  }, [loc]);
  return null;
}

/** The current router location of the last `renderPage`. */
export const currentLocation = () => lastLocation;

/** One page with providers, without the auth gate; `before` are earlier history entries. */
export function renderPage(
  node: ReactNode,
  { path = "/", route = "*", before = [] as string[] } = {},
) {
  return render(
    <QueryClientProvider client={testClient()}>
      <MemoryRouter initialEntries={[...before, path]} initialIndex={before.length}>
        <LocationSpy />
        <LeavePrompt />
        <Routes>
          <Route path={route} element={node} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

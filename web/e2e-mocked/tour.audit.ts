import { audit } from "./scene";

// Pages no other audit opens: each is rendered, checked for the shared layout problems and
// photographed at both sizes and themes.
audit("tour", () => ({}), [
  { name: "activity", route: "/activity" },
  { name: "history", route: "/history" },
  { name: "logs", route: "/logs" },
  { name: "upcoming", route: "/upcoming" },
  { name: "import", route: "/indexers/import" },
  { name: "smart stats", route: "/smart-indexing/stats" },
  { name: "arr request", route: "/indexers/requests/arr/1" },
  { name: "settings", route: "/settings" },
  { name: "notfound", route: "/nope" },
]);

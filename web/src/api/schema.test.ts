// @vitest-environment node
import committed from "./schema.d.ts?raw";
import openapiTS, { astToString, COMMENT_HEADER } from "openapi-typescript";
import { describe, expect, it } from "vitest";

// SPEC §9.1: the committed types must match the committed OpenAPI document.
// Regenerate with `pnpm run gen:api` when this fails.
describe("schema.d.ts", () => {
  it("matches what openapi-typescript generates from openapi.json", async () => {
    const doc = new URL("./openapi.json", import.meta.url);
    const fresh = `${COMMENT_HEADER}${astToString(await openapiTS(doc, { silent: true }))}`;
    expect(committed).toBe(fresh);
  });
});

import { getNonce } from "get-nonce";
import { afterEach, describe, expect, it } from "vitest";
import { applyCspNonce } from "./nonce";

afterEach(() => {
  document.head.querySelectorAll('meta[name="csp-nonce"]').forEach((m) => m.remove());
});

function meta(content: string) {
  const m = document.createElement("meta");
  m.name = "csp-nonce";
  m.content = content;
  document.head.append(m);
}

describe("applyCspNonce", () => {
  it("passes the server's nonce to the style injector", () => {
    meta("0123456789abcdef0123456789abcdef");
    expect(applyCspNonce()).toBe("0123456789abcdef0123456789abcdef");
    expect(getNonce()).toBe("0123456789abcdef0123456789abcdef");
  });

  it("ignores a missing or malformed nonce", () => {
    expect(applyCspNonce()).toBeNull();
    meta("");
    expect(applyCspNonce()).toBeNull();
    meta("x' ; script-src *");
    expect(applyCspNonce()).toBeNull();
  });
});

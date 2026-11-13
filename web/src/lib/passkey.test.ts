import { afterEach, describe, expect, it, vi } from "vitest";
import { ShownError } from "../api/client";
import { b64url, createPasskey, getPasskey, passkeyBlocker, unb64url } from "./passkey";

const bytes = (...n: number[]) => new Uint8Array(n);

afterEach(() => vi.unstubAllGlobals());

function stubCredentials(impl: Partial<CredentialsContainer>) {
  vi.stubGlobal("navigator", { ...navigator, credentials: impl });
}

describe("passkeys in the browser", () => {
  it("writes and reads base64url without padding", () => {
    expect(b64url(bytes(251, 255, 254, 1))).toBe("-__-AQ");
    expect([...unb64url("-__-AQ")]).toEqual([251, 255, 254, 1]);
    expect(b64url(unb64url("AQID").buffer)).toBe("AQID");
    expect(b64url(bytes())).toBe("");
  });

  it("says why a page cannot use passkeys", () => {
    expect(passkeyBlocker("predatarr.lan", true, true)).toBeNull();
    expect(passkeyBlocker("localhost", true, true)).toBeNull();
    expect(passkeyBlocker("192.168.1.100", true, true)).toMatch(/not an IP address/);
    expect(passkeyBlocker("[::1]", true, true)).toMatch(/not an IP address/);
    expect(passkeyBlocker("predatarr.lan", false, true)).toMatch(/https/);
    expect(passkeyBlocker("predatarr.lan", true, false)).toMatch(/no passkeys/);
  });

  it("asks for a discoverable, user-verified credential and hands back what the server takes", async () => {
    const create = vi.fn(async (options: CredentialCreationOptions) => {
      void options;
      return {
        rawId: bytes(9).buffer,
        response: { clientDataJSON: bytes(1, 2).buffer, attestationObject: bytes(3, 4, 5).buffer },
      };
    });
    stubCredentials({ create: create as unknown as CredentialsContainer["create"] });
    const out = await createPasskey({
      challenge: "AQID",
      rp: { id: "predatarr.lan", name: "predatarr" },
      user: { id: "AAAAAAAAAAE", name: "admin" },
      algorithms: [-7, -8, -257],
      timeout_ms: 300_000,
      exclude: ["CQ"],
    });
    expect(out).toEqual({ client_data_json: "AQI", attestation_object: "AwQF" });
    const asked = create.mock.calls[0]?.[0].publicKey;
    if (!asked) throw new Error("the device was not asked");
    expect(asked.authenticatorSelection).toEqual({
      residentKey: "required",
      userVerification: "required",
    });
    expect(asked.attestation).toBe("none");
    expect(asked.pubKeyCredParams.map((p) => p.alg)).toEqual([-7, -8, -257]);
    expect([...(asked.challenge as Uint8Array)]).toEqual([1, 2, 3]);
    const excluded = (asked.excludeCredentials ?? []).map((c) => [...(c.id as Uint8Array)]);
    expect(excluded).toEqual([[9]]);
    expect(asked.user.name).toBe("admin");
  });

  it("names no credential at sign-in and sends the user handle only when there is one", async () => {
    const answer = (userHandle: ArrayBuffer | null) => ({
      rawId: bytes(7, 7).buffer,
      response: {
        clientDataJSON: bytes(1).buffer,
        authenticatorData: bytes(2).buffer,
        signature: bytes(3).buffer,
        userHandle,
      },
    });
    const get = vi.fn(async (options?: CredentialRequestOptions) => {
      void options;
      return answer(bytes(0, 1).buffer);
    });
    stubCredentials({ get: get as unknown as CredentialsContainer["get"] });
    const options = { challenge: "AQID", rp_id: "predatarr.lan", timeout_ms: 300_000 };
    expect(await getPasskey(options)).toEqual({
      credential_id: "Bwc",
      client_data_json: "AQ",
      authenticator_data: "Ag",
      signature: "Aw",
      user_handle: "AAE",
    });
    const asked = get.mock.calls[0]?.[0]?.publicKey;
    expect(asked?.rpId).toBe("predatarr.lan");
    expect(asked?.userVerification).toBe("required");
    expect(asked?.allowCredentials).toBeUndefined();
    get.mockResolvedValueOnce(answer(null));
    expect(await getPasskey(options)).not.toHaveProperty("user_handle");
  });

  it("words a closed prompt, a second passkey on one device and a refused page", async () => {
    const fail = (name: string) =>
      vi.fn(async () => {
        throw Object.assign(new Error("x"), { name });
      });
    const options = { challenge: "AQID", rp_id: "predatarr.lan", timeout_ms: 1 };
    stubCredentials({ get: fail("NotAllowedError") as unknown as CredentialsContainer["get"] });
    await expect(getPasskey(options)).rejects.toThrow(/closed or ran out/);
    stubCredentials({ get: fail("SecurityError") as unknown as CredentialsContainer["get"] });
    await expect(getPasskey(options)).rejects.toBeInstanceOf(ShownError);
    stubCredentials({
      create: fail("InvalidStateError") as unknown as CredentialsContainer["create"],
    });
    await expect(
      createPasskey({
        challenge: "AQID",
        rp: { id: "a", name: "predatarr" },
        user: { id: "AQ", name: "admin" },
        algorithms: [-7],
        timeout_ms: 1,
        exclude: [],
      }),
    ).rejects.toThrow(/already holds a passkey/);
    stubCredentials({ get: (async () => null) as unknown as CredentialsContainer["get"] });
    await expect(getPasskey(options)).rejects.toThrow(/sent no passkey/);
  });
});

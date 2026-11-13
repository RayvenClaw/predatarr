/**
 * Passkeys in the browser (SPEC §8.1): turning predatarr's options into what
 * `navigator.credentials` takes, and its answer into what predatarr takes. Binary values travel
 * as base64url without padding.
 */
import { ShownError, type Schemas } from "../api/client";

export { passkeyBlocker } from "./passkeySupport";

export function b64url(bytes: ArrayBuffer | Uint8Array): string {
  const view = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  let text = "";
  for (const b of view) text += String.fromCharCode(b);
  return btoa(text).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

export function unb64url(text: string): Uint8Array<ArrayBuffer> {
  const plain = atob(text.replace(/-/g, "+").replace(/_/g, "/"));
  const out = new Uint8Array(new ArrayBuffer(plain.length));
  for (let i = 0; i < plain.length; i++) out[i] = plain.charCodeAt(i);
  return out;
}

/** What the browser's refusal means, in words; anything else is passed on as it is. */
function explain(e: unknown, adding: boolean): unknown {
  const name = (e as { name?: unknown } | null)?.name;
  if (name === "NotAllowedError") {
    return new ShownError("The passkey prompt was closed or ran out. Nothing was changed.");
  }
  if (name === "InvalidStateError" && adding) {
    return new ShownError("This device already holds a passkey for this account.");
  }
  if (name === "SecurityError") {
    return new ShownError(
      "The browser refused: passkeys need https with a trusted certificate and a name, not an IP address.",
    );
  }
  if (name === "AbortError") return e;
  return e instanceof Error ? new ShownError("The browser could not use a passkey here.") : e;
}

/** Ask the device to make a passkey; what `POST /auth/passkeys/register` takes besides the name. */
export async function createPasskey(
  options: Schemas["PasskeyCreateOptions"],
): Promise<{ client_data_json: string; attestation_object: string }> {
  let made: Credential | null;
  try {
    made = await navigator.credentials.create({
      publicKey: {
        challenge: unb64url(options.challenge),
        rp: options.rp,
        user: {
          id: unb64url(options.user.id),
          name: options.user.name,
          displayName: options.user.name,
        },
        pubKeyCredParams: options.algorithms.map((alg) => ({ type: "public-key", alg })),
        timeout: options.timeout_ms,
        excludeCredentials: options.exclude.map((id) => ({
          type: "public-key",
          id: unb64url(id),
        })),
        authenticatorSelection: { residentKey: "required", userVerification: "required" },
        attestation: "none",
      },
    });
  } catch (e) {
    throw explain(e, true);
  }
  const response = (made as PublicKeyCredential | null)?.response as
    | AuthenticatorAttestationResponse
    | undefined;
  if (!response?.attestationObject) throw new ShownError("The device made no passkey.");
  return {
    client_data_json: b64url(response.clientDataJSON),
    attestation_object: b64url(response.attestationObject),
  };
}

/** Ask for a passkey of this site and a signature; what `POST /auth/passkeys/login` takes. */
export async function getPasskey(
  options: Schemas["PasskeyGetOptions"],
): Promise<Schemas["PasskeyLogin"]> {
  let got: Credential | null;
  try {
    got = await navigator.credentials.get({
      publicKey: {
        challenge: unb64url(options.challenge),
        rpId: options.rp_id,
        timeout: options.timeout_ms,
        userVerification: "required",
      },
    });
  } catch (e) {
    throw explain(e, false);
  }
  const credential = got as PublicKeyCredential | null;
  const response = credential?.response as AuthenticatorAssertionResponse | undefined;
  if (!credential || !response?.signature) throw new ShownError("The device sent no passkey.");
  return {
    credential_id: b64url(credential.rawId),
    client_data_json: b64url(response.clientDataJSON),
    authenticator_data: b64url(response.authenticatorData),
    signature: b64url(response.signature),
    ...(response.userHandle && response.userHandle.byteLength > 0
      ? { user_handle: b64url(response.userHandle) }
      : {}),
  };
}

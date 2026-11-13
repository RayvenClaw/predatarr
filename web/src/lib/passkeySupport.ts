/**
 * Whether passkeys can work on this page (SPEC §8.1). Apart from `passkey.ts` so that the sign-in
 * page, which is in the first bundle, carries only this and loads the rest when the button is used.
 */

/** An IPv4 or IPv6 address as a browser shows it in `location.hostname`. */
const isAddress = (host: string) => /^\d{1,3}(\.\d{1,3}){3}$/.test(host) || host.includes(":");

/**
 * Why passkeys cannot work on this page, or `null`. WebAuthn names the site by a domain, so a page
 * opened by IP address has none; and it needs a secure context.
 */
export function passkeyBlocker(
  host: string = window.location.hostname,
  secure: boolean = window.isSecureContext,
  supported: boolean = typeof window.PublicKeyCredential === "function",
): string | null {
  if (!supported) return "This browser has no passkeys.";
  if (!secure) return "Passkeys need https.";
  if (isAddress(host)) {
    return "Passkeys need predatarr opened under a name such as predatarr.lan, not an IP address.";
  }
  return null;
}

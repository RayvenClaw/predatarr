import { setNonce } from "get-nonce";

/**
 * Radix dialogs lock page scroll by injecting a <style> tag. The CSP only
 * allows styles carrying the per-request nonce the server writes into
 * <meta name="csp-nonce">, so hand that nonce to the injector.
 */
export function applyCspNonce(doc: Document = document): string | null {
  const nonce = doc.querySelector<HTMLMetaElement>('meta[name="csp-nonce"]')?.content ?? "";
  if (!/^[0-9a-f]{32}$/.test(nonce)) return null;
  setNonce(nonce);
  return nonce;
}

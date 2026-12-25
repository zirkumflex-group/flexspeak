/** Passkeys are made for the backend's address, not for the website's. A browser that lets
 * related sites share them (the backend's /.well-known/webauthn names this one) asks for one
 * right here; with any other the backend's own page does, in a new tab. */

const bytes = (text: string) =>
  Uint8Array.from(atob(text.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0)).buffer;

const text = (buffer: ArrayBuffer) =>
  btoa(String.fromCharCode(...new Uint8Array(buffer)))
    .replace(/\+/g, '-')
    .replace(/\//g, '_')
    .replace(/=+$/, '');

interface Credential {
  id: string;
  [more: string]: unknown;
}

/** The browser's options as JSON writes them, with base64url for bytes. */
interface Asked {
  challenge: string;
  rpId?: string;
  rp?: { id?: string; name: string };
  user?: { id: string; name: string; displayName: string };
  allowCredentials?: Credential[];
  excludeCredentials?: Credential[];
  [more: string]: unknown;
}

export interface Options {
  mode: 'create' | 'get';
  publicKey: Asked;
  /** What the page may offer instead. */
  other?: 'create' | 'get';
}

export const owner = ({ publicKey }: Options) => publicKey.rpId ?? publicKey.rp?.id ?? location.hostname;

/** Whether this page may ask for a passkey of `host`. */
export async function usable(host: string) {
  if (!window.PublicKeyCredential) return false;
  if (location.hostname === host || location.hostname.endsWith(`.${host}`)) return true;
  const known = await (
    PublicKeyCredential as unknown as { getClientCapabilities?: () => Promise<Record<string, boolean>> }
  )
    .getClientCapabilities?.()
    .catch(() => null);
  return known?.relatedOrigins === true;
}

/** Opens the browser's dialog, and gives back what the backend checks. */
export async function ask({ mode, publicKey: asked }: Options) {
  const known = (list?: Credential[]) =>
    list?.map((credential) => ({ ...credential, id: bytes(credential.id) }));
  if (mode === 'create') {
    const made = (await navigator.credentials.create({
      publicKey: {
        ...asked,
        challenge: bytes(asked.challenge),
        user: { ...asked.user!, id: bytes(asked.user!.id) },
        excludeCredentials: known(asked.excludeCredentials),
      } as unknown as PublicKeyCredentialCreationOptions,
    })) as PublicKeyCredential;
    const response = made.response as AuthenticatorAttestationResponse;
    const { credProps } = made.getClientExtensionResults();
    return {
      id: made.id,
      rawId: text(made.rawId),
      type: made.type,
      response: {
        attestationObject: text(response.attestationObject),
        clientDataJSON: text(response.clientDataJSON),
      },
      extensions: credProps ? { credProps } : {},
    };
  }
  const used = (await navigator.credentials.get({
    publicKey: {
      ...asked,
      challenge: bytes(asked.challenge),
      allowCredentials: known(asked.allowCredentials),
    } as unknown as PublicKeyCredentialRequestOptions,
  })) as PublicKeyCredential;
  const response = used.response as AuthenticatorAssertionResponse;
  return {
    id: used.id,
    rawId: text(used.rawId),
    type: used.type,
    response: {
      authenticatorData: text(response.authenticatorData),
      clientDataJSON: text(response.clientDataJSON),
      signature: text(response.signature),
      userHandle: response.userHandle ? text(response.userHandle) : null,
    },
    extensions: {},
  };
}

/** The dialog's failure, in words. */
export function explained(error: unknown) {
  switch ((error as Error)?.name) {
    case 'NotAllowedError':
      return 'The passkey dialog was closed or ran out of time. Try again.';
    case 'InvalidStateError':
      return 'This device already holds a passkey for your account. Use that one.';
    case 'NotSupportedError':
      return 'This browser or device can’t make that kind of passkey.';
    default:
      return 'The passkey dialog failed. Try again.';
  }
}

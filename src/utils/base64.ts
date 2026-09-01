/** Standard base64 helpers for raw terminal bytes crossing the JSON bridge. */

/** `String.fromCharCode` argument budget per call. */
const ENCODE_CHUNK = 0x8000;

/** Encodes raw bytes as standard base64. */
export function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let index = 0; index < bytes.length; index += ENCODE_CHUNK) {
    binary += String.fromCharCode(...bytes.subarray(index, index + ENCODE_CHUNK));
  }
  return btoa(binary);
}

/** Decodes standard base64 into raw bytes. */
export function base64ToBytes(encoded: string): Uint8Array {
  const binary = atob(encoded);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) {
    bytes[index] = binary.charCodeAt(index);
  }
  return bytes;
}

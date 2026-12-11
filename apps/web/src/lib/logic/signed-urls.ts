/**
 * A URL the server signs for the bucket is a secret while it lasts: its
 * signature, and the key it names, are taken out of any text that is shown or
 * reported.
 */

/** The query parameters of a signed URL that are its secrets. */
const SIGNED_SECRETS = /(X-Amz-(?:Signature|Credential|Security-Token)=)[^&\s"'<>]*/giu;

/** `text` with the signature and key of any signed URL in it taken out. */
export const withoutSignatures = (text: string): string =>
  text.replace(SIGNED_SECRETS, '$1<redacted>');

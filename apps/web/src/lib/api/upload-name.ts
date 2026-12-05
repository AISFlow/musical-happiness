/**
 * The one name a file is sent to the server under: its name composed (NFC), as Windows and
 * the web give it, whichever system picked the file (macOS gives Korean decomposed, NFD).
 * Every upload sends its file's name through here: the part of a form (`fileForm`) and the
 * name of an upload in parts (`uploadName`). The server reads the name one way too
 * (`CleanFilename`: its last segment, composed, cut to 255 bytes).
 */

/** The name `file` is sent under: its name in NFC. */
export function uploadName(file: File): string {
  return file.name.normalize('NFC');
}

declare const madeByFileForm: unique symbol;

/**
 * A form `fileForm` made: the one form a request sends (`RequestOptions.form`), so
 * that no file goes under a name of its own.
 */
export type FileForm = FormData & { readonly [madeByFileForm]: true };

/** A `multipart/form-data` form whose part `file` carries `file` under its upload name. */
export function fileForm(file: File): FileForm {
  const form = new FormData();
  form.set('file', file, uploadName(file));
  return form as FileForm;
}

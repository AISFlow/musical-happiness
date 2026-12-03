/**
 * Which editor asked for the academic studio, and whether it is open: made
 * by the page that draws bodies, handed to its editors as `show` and to its
 * AcademicStudioHost, which loads the studio on the first opening.
 */
import type { Editor } from '@tiptap/core';

export class AcademicStudioOpener {
  open = $state(false);
  editor = $state.raw<Editor | undefined>();

  /** Opens the studio for `target`, the editor whose body it puts into. */
  readonly show = (target: Editor): void => {
    this.editor = target;
    this.open = true;
  };
}

// The buttons that move through steps: the first pages, the tour on the
// map, and Rehearse. They sit in one place on the screen, the bottom right
// corner, whatever the step says and whichever of the three is shown, so
// someone who keeps pressing Next never has to look for it again.
//
// Next is always the right-most button and Back is just left of it, both
// with a fixed width, so a longer label ("Rehearse") moves neither. Buttons
// that come and go ("Return", "Show on map") sit on the left of the bar.

import type { ComponentChildren, Ref } from "preact";

interface Button {
  label?: string;
  title?: string;
  disabled?: boolean;
  /** Pressed, but waiting for the map: shown dimmed. */
  busy?: boolean;
  onClick: () => void;
  ref?: Ref<HTMLButtonElement>;
}

interface Props {
  /** Buttons on the left of the bar, which may come and go. */
  extra?: ComponentChildren;
  /** Left out where there is no going back, like in Rehearse. */
  back?: Button;
  next: Button & { label: string };
  /** The bar of the first pages spans the window; the others sit under the side panel. */
  wide?: boolean;
}

/** A key that is held down presses a button once, not many times. */
const once = (event: KeyboardEvent) => {
  if (event.repeat) event.preventDefault();
};

export function StepBar({ extra, back, next, wide }: Props) {
  return (
    <div class={wide ? "step-bar is-wide" : "step-bar"}>
      {extra}
      <span class="step-bar-space" />
      {back && (
        <button
          type="button"
          class="btn step-back"
          title={back.title}
          disabled={back.disabled}
          onKeyDown={once}
          onClick={back.onClick}
        >
          {back.label ?? "Back"}
        </button>
      )}
      <button
        ref={next.ref}
        type="button"
        class={next.busy ? "btn accent step-next is-busy" : "btn accent step-next"}
        aria-busy={next.busy}
        title={next.title}
        disabled={next.disabled}
        onKeyDown={once}
        onClick={next.onClick}
      >
        {next.label}
      </button>
    </div>
  );
}

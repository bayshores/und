// The guided tour: one stop at a time. Each stop moves the map to the
// thing it talks about. After the last stop comes an end screen.

import { useEffect, useRef } from "preact/hooks";
import type { Tour } from "./api";
import { Coded } from "./Coded";
import { DockHead } from "./Dock";

interface Props {
  tour: Tour | null;
  /** The stop being shown, counted from 1. One more than the number of
      stops is the end screen. */
  stop: number;
  /** True when the panel below already describes the thing this stop is about. */
  described: boolean;
  /** True when the user has moved the map away from this stop. */
  away: boolean;
  onStop: (stop: number) => void;
  onEnd: () => void;
  onRehearse: () => void;
}

const END = "End the tour (Esc)";

/** A key that is held down presses a button once, not many times. */
const once = (event: KeyboardEvent) => {
  if (event.repeat) event.preventDefault();
};

export function TourPanel({ tour, stop, described, away, onStop, onEnd, onRehearse }: Props) {
  /** The button that goes on: Next, Finish or Rehearse. */
  const onward = useRef<HTMLButtonElement>(null);
  // Which way the tour moved to reach this stop. The new words come in
  // from that side.
  const seen = useRef({ stop, back: false });
  if (seen.current.stop !== stop) seen.current = { stop, back: stop < seen.current.stop };

  // The keyboard starts on the button that goes on, and comes back to it
  // when the button it was on is gone or cannot be pressed any more.
  const ready = tour !== null;
  useEffect(() => {
    if (ready) onward.current?.focus({ preventScroll: true });
  }, [ready]);
  useEffect(() => {
    const active = document.activeElement;
    const lost = !active || active === document.body || (active instanceof HTMLButtonElement && active.disabled);
    if (lost) onward.current?.focus({ preventScroll: true });
  }, [stop]);

  if (!tour) {
    return (
      <div class="dock-pane tour">
        <DockHead title="Tour" note="Loading…" closeLabel={END} onClose={onEnd} />
      </div>
    );
  }
  const total = tour.steps.length;
  if (total === 0) {
    return (
      <div class="dock-pane tour">
        <DockHead title="Tour" closeLabel={END} onClose={onEnd} />
        <p class="dock-text">There is nothing to tour yet. Scan a project with source files first.</p>
      </div>
    );
  }
  const atEnd = stop > total;
  const step = atEnd ? null : tour.steps[stop - 1];

  return (
    <section class="dock-pane tour" aria-label="Guided tour">
      <DockHead title="Tour" note={atEnd ? undefined : `${stop} / ${total}`} closeLabel={END} onClose={onEnd} />
      <ol class="tour-steps">
        {tour.steps.map((one, index) => (
          <li key={index}>
            <button
              type="button"
              class={index < stop ? "tour-step is-done" : "tour-step"}
              aria-label={`Stop ${index + 1}: ${one.title}`}
              aria-current={index + 1 === stop ? "step" : undefined}
              title={`${index + 1}. ${one.title}`}
              onClick={() => onStop(index + 1)}
            />
          </li>
        ))}
      </ol>
      <div aria-live="polite">
        {/* The key makes a fresh element per stop, which replays the short arrival animation. */}
        <div class={seen.current.back ? "dock-body tour-body is-back" : "dock-body tour-body"} key={stop}>
          <h3 class="lead">{step ? step.title : "End of the tour"}</h3>
          <p>
            {step ? (
              <Coded text={described && step.why ? step.why : step.text} />
            ) : (
              "Those were the main parts of this project. Rehearse asks you questions about it, so you can check what you remember."
            )}
          </p>
        </div>
      </div>
      <div class="actions tour-actions">
        <button
          type="button"
          class="btn"
          title="Previous stop (←)"
          disabled={stop <= 1}
          onKeyDown={once}
          onClick={() => onStop(stop - 1)}
        >
          Back
        </button>
        {atEnd ? (
          <>
            <button key="rehearse" ref={onward} type="button" class="btn accent" onKeyDown={once} onClick={onRehearse}>
              Rehearse
            </button>
            <button type="button" class="btn" onKeyDown={once} onClick={() => onStop(1)}>
              Start again
            </button>
          </>
        ) : (
          <button
            key="next"
            ref={onward}
            type="button"
            class="btn accent"
            title={stop === total ? "Finish the tour (→)" : "Next stop (→)"}
            onKeyDown={once}
            onClick={() => onStop(stop + 1)}
          >
            {stop === total ? "Finish" : "Next"}
          </button>
        )}
        {away && !atEnd && (
          <button type="button" class="btn" title="Move the map back to this stop" onClick={() => onStop(stop)}>
            Return to stop
          </button>
        )}
        {tour.source === "ai" && !atEnd && (
          <span class="faint" title="An AI wrote the words of this tour. Every stop is a real part of your project.">
            AI-written
          </span>
        )}
      </div>
    </section>
  );
}

// The guided tour: one stop at a time. Each stop moves the map to the
// thing it talks about. After the last stop comes an end screen with the
// project in one paragraph, to say out loud or copy.

import { useEffect, useRef, useState } from "preact/hooks";
import type { Tour } from "./api";
import { Coded } from "./Coded";
import { DockHead } from "./Dock";
import { StepBar } from "./StepBar";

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
  /** True while the map waits for the views on the way to the next stop. */
  busy: boolean;
}

const END = "End the tour (Esc)";


export function TourPanel({ tour, stop, described, away, onStop, onEnd, onRehearse, busy }: Props) {
  /** The button that goes on: Next, Finish or Rehearse. */
  const onward = useRef<HTMLButtonElement>(null);
  // "Copied" shows on the Copy button for a moment.
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1600);
    return () => clearTimeout(timer);
  }, [copied]);
  const copy = (text: string) => {
    navigator.clipboard
      .writeText(text)
      .then(() => setCopied(true))
      .catch(() => {});
  };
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

  if (!tour || tour.steps.length === 0) {
    return (
      <div class="dock-pane tour">
        <DockHead title="Tour" note={tour ? undefined : "Loading…"} closeLabel={END} onClose={onEnd} />
        {tour && <p class="dock-text">There is nothing to tour yet. Scan a project with source files first.</p>}
        {/* The bar is there while the tour loads too, so Next does not appear later in another place. */}
        <StepBar back={{ disabled: true, onClick: () => {} }} next={{ label: "Next", disabled: true, onClick: () => {} }} />
      </div>
    );
  }
  const total = tour.steps.length;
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
          <h3 class="lead">{step ? step.title : "Explain it in 30 seconds"}</h3>
          {step ? (
            <p>
              <Coded text={described && step.why ? step.why : step.text} />
            </p>
          ) : (
            <>
              <p class="tour-explain">{tour.explain}</p>
              <p class="faint">Say it out loud, or copy it. Rehearse then asks you questions to check what you remember.</p>
              <div class="actions">
                <button type="button" class="btn" onClick={() => copy(tour.explain)}>
                  {copied ? "Copied" : "Copy"}
                </button>
              </div>
            </>
          )}
          {tour.source === "ai" && !atEnd && (
            <p class="faint" title="An AI wrote the words of this tour. Every stop is a real part of your project.">
              AI-written
            </p>
          )}
        </div>
      </div>
      {/* Back and Next stay in one place, the bottom right of the window,
          whatever the stop says. Buttons that come and go sit on the left. */}
      <StepBar
        extra={
          atEnd ? (
            <button type="button" class="btn" title={END} onClick={onEnd}>
              Done
            </button>
          ) : (
            away && (
              <button type="button" class="btn" title="Move the map back to this stop" onClick={() => onStop(stop)}>
                Return
              </button>
            )
          )
        }
        back={{ disabled: stop <= 1, title: "Previous stop (←)", onClick: () => onStop(stop - 1) }}
        next={
          atEnd
            ? { label: "Rehearse", title: "Questions about this project", onClick: onRehearse, ref: onward }
            : {
                label: stop === total ? "Finish" : "Next",
                title: stop === total ? "Finish the tour (→)" : "Next stop (→)",
                busy,
                onClick: () => onStop(stop + 1),
                ref: onward,
              }
        }
      />
    </section>
  );
}

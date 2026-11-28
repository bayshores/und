// The guided tour: one stop at a time, with Back and Next. Each stop
// moves the map to the thing it talks about.

import type { Tour } from "./api";
import { Coded } from "./Coded";
import { DockHead } from "./Dock";

interface Props {
  tour: Tour | null;
  /** The stop being shown, counted from 1. */
  stop: number;
  /** True when the panel below already describes the thing this stop is about. */
  described: boolean;
  onStop: (stop: number) => void;
  onEnd: () => void;
}

const END = "End the tour";

export function TourPanel({ tour, stop, described, onStop, onEnd }: Props) {
  if (!tour) {
    return (
      <div class="dock-pane">
        <DockHead title="Tour" note="Loading…" closeLabel={END} onClose={onEnd} />
      </div>
    );
  }
  const total = tour.steps.length;
  const step = tour.steps[Math.min(stop, total) - 1];
  if (!step) {
    return (
      <div class="dock-pane">
        <DockHead title="Tour" closeLabel={END} onClose={onEnd} />
        <p class="dock-text">There is nothing to tour yet. Scan a project with source files first.</p>
      </div>
    );
  }
  const isLast = stop >= total;
  return (
    <section class="dock-pane" aria-label="Guided tour">
      <DockHead title="Tour" note={`${stop} / ${total}`} closeLabel={END} onClose={onEnd} />
      <div class="dock-body">
        <h3 class="lead">{step.title}</h3>
        <p>
          <Coded text={described && step.why ? step.why : step.text} />
        </p>
        <div class="actions">
          <button type="button" class="btn" disabled={stop <= 1} onClick={() => onStop(stop - 1)}>
            Back
          </button>
          {isLast ? (
            <button type="button" class="btn accent" onClick={onEnd}>
              Finish
            </button>
          ) : (
            <button type="button" class="btn accent" onClick={() => onStop(stop + 1)}>
              Next
            </button>
          )}
          {tour.source === "ai" && (
            <span class="faint" title="An AI wrote the words of this tour. Every stop is a real part of your project.">
              AI-written
            </span>
          )}
        </div>
      </div>
    </section>
  );
}

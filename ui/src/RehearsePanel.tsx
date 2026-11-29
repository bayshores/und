// Rehearse: questions about your own project, one at a time. Every right
// answer is a link the scan proved in the code, so no answer is a guess.

import { useEffect, useRef, useState } from "preact/hooks";
import { api, type Question } from "./api";
import { Coded } from "./Coded";
import { DockHead } from "./Dock";
import { isTyping } from "./Search";
import { StepBar } from "./StepBar";

/** A long name may wrap only after a `/`, `.` or `_`, never inside a word:
    "src/features/" + "OswellExperience.tsx". */
function breakable(text: string) {
  return text.split(/(?<=[/._])/).map((piece, index) => (index === 0 ? piece : [<wbr key={index} />, piece]));
}

interface Props {
  /** Show the thing a question is about on the map. */
  onShow: (view: string, node: string) => void;
  onEnd: () => void;
}

const LETTERS = "abcdefgh";
const END = "Stop rehearsing";

export function RehearsePanel({ onShow, onEnd }: Props) {
  /** Goes up by one for every new set of questions. */
  const [round, setRound] = useState(0);
  const [questions, setQuestions] = useState<Question[] | null>(null);
  const [failed, setFailed] = useState(false);
  /** The question being shown, counted from 0. */
  const [at, setAt] = useState(0);
  /** The choice the user picked for it, or `null` before they pick. */
  const [picked, setPicked] = useState<number | null>(null);
  const [right, setRight] = useState(0);
  /** The Rehearse pane itself, so focus enters it when opened and stays here
      between questions while Next is disabled. */
  const pane = useRef<HTMLElement>(null);
  /** The button that goes on: Next, Score or New questions. */
  const onward = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    let alive = true;
    setQuestions(null);
    setFailed(false);
    setAt(0);
    setPicked(null);
    setRight(0);
    api
      .rehearse()
      .then((loaded) => alive && (loaded ? setQuestions(loaded) : setFailed(true)))
      .catch(() => alive && setFailed(true));
    return () => {
      alive = false;
    };
  }, [round]);

  const question = questions?.[at] ?? null;
  const answered = question !== null && picked !== null;
  const done = questions !== null && questions.length > 0 && question === null;
  const pick = (choice: number) => {
    if (!question || picked !== null) return;
    setPicked(choice);
    if (choice === question.answer) setRight(right + 1);
  };
  const next = () => {
    setPicked(null);
    setAt(at + 1);
  };

  // Move keyboard focus into Rehearse when it opens and back onto the pane
  // when a new question or round starts (where Next is disabled). Once an
  // answer is picked, or on the Done screen, focus goes to the onward button
  // so Enter goes on.
  useEffect(() => {
    if (answered || done) onward.current?.focus({ preventScroll: true });
    else pane.current?.focus({ preventScroll: true });
  }, [answered, done, at, round]);

  // The keys A to D pick an answer, Enter goes on to the next question.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.repeat || isTyping(event.target) || event.metaKey || event.ctrlKey || event.altKey) return;
      const target = event.target as Element | null;
      const button = target?.closest?.("button");
      if (question) {
        if (picked === null) {
          const choice = LETTERS.indexOf(event.key.toLowerCase());
          if (choice >= 0 && choice < question.choices.length) {
            event.preventDefault();
            pick(choice);
          }
        } else if (
          event.key === "Enter" &&
          (!button || (button.classList.contains("choice") && button.getAttribute("aria-disabled") === "true"))
        ) {
          // On a live button (Next, Show on map, Close), Enter presses that
          // button. On a disabled answer choice or no button, Enter goes on.
          event.preventDefault();
          next();
        }
      } else if (done && event.key === "Enter" && !button && target && pane.current?.contains(target)) {
        event.preventDefault();
        setRound(round + 1);
      }
    };
    addEventListener("keydown", onKey);
    return () => removeEventListener("keydown", onKey);
  });

  if (failed || !questions || questions.length === 0) {
    return (
      <section class="dock-pane" aria-label="Rehearse" ref={pane} tabIndex={-1}>
        <DockHead title="Rehearse" note={!failed && !questions ? "Loading…" : undefined} closeLabel={END} onClose={onEnd} />
        {failed && <p class="dock-text">The questions could not be loaded. Update the und program and try again.</p>}
        {questions?.length === 0 && (
          <p class="dock-text">
            This project has too few linked functions to make questions from. Questions need functions that call each
            other.
          </p>
        )}
        <StepBar next={{ label: "Next", disabled: true, onClick: () => {} }} />
      </section>
    );
  }

  const total = questions.length;
  if (!question) {
    return (
      <section class="dock-pane" aria-label="Rehearse" ref={pane} tabIndex={-1}>
        <DockHead title="Rehearse" note="Done" closeLabel={END} onClose={onEnd} />
        <div class="dock-body">
          <h3 class="lead" aria-live="polite">
            {right} of {total} right
          </h3>
        </div>
        <StepBar next={{ label: "New questions", onClick: () => setRound(round + 1), ref: onward }} />
      </section>
    );
  }

  return (
    <section class="dock-pane" aria-label="Rehearse" ref={pane} tabIndex={-1}>
      <DockHead title="Rehearse" note={`${at + 1} / ${total}`} closeLabel={END} onClose={onEnd} />
      <div class="dock-body">
        <h3 class="lead">
          <Coded text={question.prompt} />
        </h3>
        <ol class="choices">
          {question.choices.map((choice, index) => {
            const isAnswer = answered && index === question.answer;
            const isMiss = answered && index === picked && !isAnswer;
            return (
              <li key={choice.id}>
                <button
                  type="button"
                  class={`choice${isAnswer ? " is-right" : ""}${isMiss ? " is-wrong" : ""}`}
                  aria-disabled={answered}
                  onClick={() => pick(index)}
                >
                  <kbd class="choice-key">{LETTERS[index].toUpperCase()}</kbd>
                  <span class="choice-label">{breakable(choice.label)}</span>
                  {isAnswer && <span class="choice-note">correct</span>}
                  {isMiss && <span class="choice-note">your pick</span>}
                </button>
              </li>
            );
          })}
        </ol>
        <div aria-live="polite">
          {answered && (
            <p>
              <Coded text={question.explanation} />
            </p>
          )}
        </div>
      </div>
      {/* Next is there from the start, in the same place, and can be pressed
          once an answer is picked. */}
      <StepBar
        extra={
          answered && (
            <button type="button" class="btn" onClick={() => onShow(question.view, question.node)}>
              Show on map
            </button>
          )
        }
        next={{
          label: at + 1 < total ? "Next" : "Score",
          title: answered ? "Next question (Enter)" : "Pick an answer first (A to D)",
          disabled: !answered,
          onClick: next,
          ref: onward,
        }}
      />
    </section>
  );
}

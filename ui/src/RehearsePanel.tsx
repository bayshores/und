// Rehearse: questions about your own project, one at a time. Every right
// answer is a link the scan proved in the code, so no answer is a guess.

import { useEffect, useState } from "preact/hooks";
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
  const pick = (choice: number) => {
    if (!question || picked !== null) return;
    setPicked(choice);
    if (choice === question.answer) setRight(right + 1);
  };
  const next = () => {
    setPicked(null);
    setAt(at + 1);
  };

  // The keys A to D pick an answer, Enter goes on to the next question.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!question || isTyping(event.target) || event.metaKey || event.ctrlKey || event.altKey) return;
      if (picked === null) {
        const choice = LETTERS.indexOf(event.key.toLowerCase());
        if (choice >= 0 && choice < question.choices.length) pick(choice);
      } else if (event.key === "Enter" && !(event.target as HTMLElement).closest?.("button")) {
        // On a button, Enter already presses that button.
        next();
      }
    };
    addEventListener("keydown", onKey);
    return () => removeEventListener("keydown", onKey);
  });

  if (failed || !questions || questions.length === 0) {
    return (
      <div class="dock-pane">
        <DockHead title="Rehearse" note={!failed && !questions ? "Loading…" : undefined} closeLabel={END} onClose={onEnd} />
        {failed && <p class="dock-text">The questions could not be loaded. Update the und program and try again.</p>}
        {questions?.length === 0 && (
          <p class="dock-text">
            This project has too few linked functions to make questions from. Questions need functions that call each
            other.
          </p>
        )}
        <StepBar next={{ label: "Next", disabled: true, onClick: () => {} }} />
      </div>
    );
  }

  const total = questions.length;
  if (!question) {
    return (
      <section class="dock-pane" aria-label="Rehearse">
        <DockHead title="Rehearse" note="Done" closeLabel={END} onClose={onEnd} />
        <div class="dock-body">
          <h3 class="lead" aria-live="polite">
            {right} of {total} right
          </h3>
        </div>
        <StepBar next={{ label: "New questions", onClick: () => setRound(round + 1) }} />
      </section>
    );
  }

  const answered = picked !== null;
  return (
    <section class="dock-pane" aria-label="Rehearse">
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
        }}
      />
    </section>
  );
}

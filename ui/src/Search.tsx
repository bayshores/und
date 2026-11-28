// The search box in the top bar. It finds files, functions and classes by
// name and takes you to the place on the map where the match is drawn.

import { useEffect, useRef, useState } from "preact/hooks";
import { api, type SearchHit } from "./api";
import { kindName } from "./words";

/** True when the user is typing into a field, so shortcuts must stay out of the way. */
export function isTyping(target: EventTarget | null): boolean {
  const element = target as HTMLElement | null;
  return !!element && (element.tagName === "INPUT" || element.tagName === "TEXTAREA" || element.isContentEditable);
}

export function Search({ onPick }: { onPick: (hit: SearchHit) => void }) {
  const [text, setText] = useState("");
  const [hits, setHits] = useState<SearchHit[] | null>(null);
  const [at, setAt] = useState(0);
  const [open, setOpen] = useState(false);
  const input = useRef<HTMLInputElement>(null);

  // Ask the server a moment after the user stops typing.
  useEffect(() => {
    const query = text.trim();
    if (!query) {
      setHits(null);
      return;
    }
    let alive = true;
    const timer = setTimeout(() => {
      api
        .search(query)
        .then((found) => {
          if (!alive) return;
          setHits(found ?? []);
          setAt(0);
        })
        .catch(() => alive && setHits([]));
    }, 120);
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [text]);

  // Pressing "/" anywhere jumps to the search box.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "/" && !isTyping(event.target) && !event.metaKey && !event.ctrlKey) {
        event.preventDefault();
        input.current?.focus();
        input.current?.select();
      }
    };
    addEventListener("keydown", onKey);
    return () => removeEventListener("keydown", onKey);
  }, []);

  const pick = (hit: SearchHit) => {
    setOpen(false);
    setText("");
    input.current?.blur();
    onPick(hit);
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape") {
      setOpen(false);
      input.current?.blur();
      return;
    }
    if (!hits?.length) return;
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setAt((at + 1) % hits.length);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setAt((at - 1 + hits.length) % hits.length);
    } else if (event.key === "Enter") {
      event.preventDefault();
      pick(hits[at]);
    }
  };

  const showList = open && hits !== null;

  return (
    <div class="search" onFocusOut={(event) => !event.currentTarget.contains(event.relatedTarget as Node | null) && setOpen(false)}>
      <input
        ref={input}
        type="search"
        // Preact's types only allow this role together with a `list`
        // attribute, but a custom result list is a valid use of it too.
        {...({ role: "combobox" } as object)}
        aria-label="Find a file, function or class"
        aria-expanded={showList}
        aria-controls="search-results"
        aria-activedescendant={showList && hits.length ? `hit-${at}` : undefined}
        placeholder="Find a file, function or class"
        autocomplete="off"
        spellcheck={false}
        value={text}
        onInput={(event) => {
          setText(event.currentTarget.value);
          setOpen(true);
        }}
        onFocus={() => setOpen(true)}
        onKeyDown={onKeyDown}
      />
      <kbd aria-hidden="true">/</kbd>
      {showList && (
        <ul id="search-results" class="search-results" role="listbox">
          {hits.length === 0 && (
            <li class="search-none">
              No file, function or class is named “{text.trim()}”.
            </li>
          )}
          {hits.map((hit, index) => (
            <li
              key={hit.id}
              id={`hit-${index}`}
              role="option"
              aria-selected={index === at}
              class={index === at ? "is-at" : ""}
              // Keep the focus in the box, so the list does not close before the click lands.
              onMouseDown={(event) => event.preventDefault()}
              onMouseMove={() => setAt(index)}
              onClick={() => pick(hit)}
            >
              <span class="hit-name">{hit.name}</span>
              <span class="hit-path">
                {hit.path && hit.path !== hit.name ? hit.path + (hit.line ? `:${hit.line}` : "") : ""}
              </span>
              <span class="hit-kind">{kindName(hit.kind, hit.subkind)}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

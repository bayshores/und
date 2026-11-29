// Loading signs that wait a moment: most answers come from this computer
// in a few milliseconds, and a sign that flashes on and off for those
// says nothing.

import { useEffect, useState } from "preact/hooks";

/** True once `waiting` has stayed true for `ms` milliseconds. */
export function useLate(waiting: boolean, ms = 300): boolean {
  const [late, setLate] = useState(false);
  useEffect(() => {
    if (!waiting) {
      setLate(false);
      return;
    }
    const timer = setTimeout(() => setLate(true), ms);
    return () => clearTimeout(timer);
  }, [waiting, ms]);
  return waiting && late;
}

import { useCallback, useEffect, useRef, useState } from "react";

export function useWarning() {
  const [warning, setWarningState] = useState<string | null>(null);
  /**
   * UI-7 follow-up: warnings auto-dismiss after 5 s so the banner
   * always reflects the most recent operation. A fresh warning cancels
   * any pending clear and starts a new 5 s window. Explicit clears
   * (loadElf, dismissWarning, unmount) also cancel the timer.
   */
  const warningTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const clearWarningTimer = useCallback(() => {
    if (warningTimerRef.current !== null) {
      clearTimeout(warningTimerRef.current);
      warningTimerRef.current = null;
    }
  }, []);
  const setWarning = useCallback(
    (message: string | null) => {
      clearWarningTimer();
      setWarningState(message);
      if (message !== null) {
        warningTimerRef.current = setTimeout(() => {
          warningTimerRef.current = null;
          setWarningState(null);
        }, 5000);
      }
    },
    [clearWarningTimer],
  );
  const dismissWarning = useCallback(() => {
    clearWarningTimer();
    setWarningState(null);
  }, [clearWarningTimer]);
  useEffect(
    () => () => {
      clearWarningTimer();
    },
    [clearWarningTimer],
  );
  return { warning, setWarning, dismissWarning };
}

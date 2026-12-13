import { useEffect, useId, useRef } from "react";

/** What Tab moves between inside a dialog: enabled fields and buttons. */
const FOCUSABLE = "input:not(:disabled), select:not(:disabled), textarea:not(:disabled), button:not(:disabled), a[href], video[tabindex], [tabindex]:not([tabindex='-1'])";

/**
 * The keys every dialog handles the same way (§9.4): Esc closes, Tab and
 * Shift+Tab wrap around inside `box`. One helper, so the dialogs can't
 * drift apart (REVIEW_ASTRA S5).
 */
export function dialogKeys(e: React.KeyboardEvent, box: HTMLElement | null, onClose: () => void): void {
  if (e.key === "Escape") {
    e.preventDefault();
    e.stopPropagation();
    onClose();
    return;
  }
  if (e.key !== "Tab" || !box) return;
  const f = [...box.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => !el.closest("[hidden], [inert]"));
  if (f.length === 0) {
    e.preventDefault();
    return;
  }
  const i = f.indexOf(document.activeElement as HTMLElement);
  if (e.shiftKey && i <= 0) {
    e.preventDefault();
    f[f.length - 1]?.focus();
  } else if (!e.shiftKey && (i === -1 || i === f.length - 1)) {
    e.preventDefault();
    f[0]?.focus();
  }
}

/**
 * A modal dialog: Esc closes, Tab stays inside, focus goes to the first
 * field (or button) on open and back to the opener on close (§9.4).
 */
export function Modal({ title, onClose, children, testId, wide, className }: { title: string; onClose: () => void; children: React.ReactNode; testId: string; wide?: boolean; className?: string }) {
  const box = useRef<HTMLDivElement>(null);
  const titleId = useId();
  useEffect(() => {
    const opener = document.activeElement as HTMLElement | null;
    const first =
      box.current?.querySelector<HTMLElement>("[data-autofocus], input:not([type=checkbox]):not([type=radio]), select, textarea") ??
      box.current?.querySelector<HTMLElement>("input, button:not(:disabled)");
    first?.focus();
    if (first instanceof HTMLInputElement && first.type === "text") first.select();
    return () => {
      if (opener?.isConnected && opener !== document.body) opener.focus();
    };
  }, []);
  const onKeyDown = (e: React.KeyboardEvent) => dialogKeys(e, box.current, onClose);
  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div ref={box} className={`modal${wide ? " modal-wide" : ""}${className ? ` ${className}` : ""}`} role="dialog" aria-modal="true" aria-labelledby={titleId} onKeyDown={onKeyDown} data-testid={testId}>
        <h2 id={titleId}>{title}</h2>
        {children}
      </div>
    </div>
  );
}

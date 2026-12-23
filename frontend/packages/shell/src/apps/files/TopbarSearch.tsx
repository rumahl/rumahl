import { useEffect, useRef, useState } from "react";
import { SearchIcon } from "../../icons";
import { ArrowRightIcon } from "./icons";
import { useI18n } from "../../i18n";

/**
 * Collapsible topbar search. Collapsed it is a round search button; clicking
 * expands the field to the left and turns the same button into the submit
 * control. Clearing or leaving an empty field folds it back into the button.
 */
export function TopbarSearch({ value, onChange }: { value: string; onChange: (value: string) => void }) {
  const { t } = useI18n();
  const [open, setOpen] = useState(() => value.length > 0);
  const input = useRef<HTMLInputElement>(null);
  const focusOnOpen = useRef(false);

  useEffect(() => {
    if (value && !open) setOpen(true);
  }, [value, open]);
  useEffect(() => {
    if (!open || !focusOnOpen.current) return;
    focusOnOpen.current = false;
    const frame = requestAnimationFrame(() => input.current?.focus());
    return () => cancelAnimationFrame(frame);
  }, [open]);

  const collapse = () => setOpen(false);
  const update = (next: string) => {
    onChange(next);
    if (!next) collapse();
  };

  return <form
    className={`files-topbar__search-shell${open ? " is-open" : ""}`}
    role="search"
    onSubmit={(event) => {
      event.preventDefault();
      if (!value.trim()) {
        collapse();
        input.current?.blur();
      } else {
        input.current?.blur();
      }
    }}
    onBlur={(event) => {
      const next = event.relatedTarget;
      if (!value && !(next instanceof Node && event.currentTarget.contains(next))) collapse();
    }}
  >
    {open ? <>
      <input
        ref={input}
        type="search"
        className="files-topbar__search-input"
        aria-label={t("files.search")}
        placeholder={t("files.search")}
        value={value}
        maxLength={255}
        onChange={(event) => update(event.target.value)}
        onKeyDown={(event) => {
          if (event.key !== "Escape") return;
          event.preventDefault();
          event.stopPropagation();
          if (value) onChange("");
          collapse();
        }}
      />
      {value
        ? <button type="button" className="files-topbar__search-clear" aria-label={t("files.clearSearch")} title={t("files.clearSearch")}
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => update("")}>×</button>
        : null}
    </> : null}
    <button
      type={open ? "submit" : "button"}
      className="files-topbar__search-button"
      aria-label={open ? t("files.searchSubmit") : t("files.search")}
      title={open ? t("files.searchSubmit") : t("files.search")}
      aria-expanded={open}
      onClick={(event) => {
        if (!open) {
          event.preventDefault();
          focusOnOpen.current = true;
          setOpen(true);
        }
      }}
    >
      {open ? <ArrowRightIcon /> : <SearchIcon />}
    </button>
  </form>;
}

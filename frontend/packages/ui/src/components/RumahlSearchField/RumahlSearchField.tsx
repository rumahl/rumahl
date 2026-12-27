import { useRef, type ComponentProps } from "react";
import { SearchIcon, WindowCloseIcon } from "../../icons";
import { RumahlInputGroup } from "../RumahlInputs/RumahlInputs";

export type RumahlSearchFieldProps = Omit<ComponentProps<typeof RumahlInputGroup>, "type" | "value" | "defaultValue" | "onChange" | "prefix" | "suffix" | "ref"> & {
  value: string;
  onValueChange: (value: string) => void;
  clearLabel: string;
};

/** Controlled search input with an accessible clear action and Escape handling. */
export function RumahlSearchField({ value, onValueChange, clearLabel, onKeyDown, className = "", disabled, readOnly, ...props }: RumahlSearchFieldProps) {
  const input = useRef<HTMLInputElement>(null);

  function clear() {
    onValueChange("");
    input.current?.focus();
  }

  return <RumahlInputGroup
    {...props}
    ref={input}
    type="search"
    className={`rumahl-search-field ${className}`.trim()}
    value={value}
    disabled={disabled}
    readOnly={readOnly}
    onChange={event => onValueChange(event.target.value)}
    onKeyDown={event => {
      onKeyDown?.(event);
      if (event.defaultPrevented || event.nativeEvent.isComposing || event.key !== "Escape" || !value || readOnly) return;
      event.preventDefault();
      event.stopPropagation();
      clear();
    }}
    prefix={<SearchIcon aria-hidden="true" />}
    suffix={value && !disabled && !readOnly ? <button className="rumahl-search-field__clear" type="button" aria-label={clearLabel} onClick={clear}>
      <WindowCloseIcon aria-hidden="true" />
    </button> : null}
  />;
}

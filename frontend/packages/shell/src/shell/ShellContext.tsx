import { createContext, useContext, type Dispatch } from "react";
import type { ShellSnapshotV1 } from "@rumahl/contracts";
import type { ShellLiveSource } from "../live-updates";
import type { ShellAction, ShellState } from "../shell-state";
import type { ShellMode } from "../routing/paths";

export interface ShellContextValue {
  snapshot: ShellSnapshotV1;
  live: ShellLiveSource | undefined;
  state: ShellState;
  dispatch: Dispatch<ShellAction>;
  mode: ShellMode;
  /** Whether the shared Glass Engine is enabled after accessibility and performance settings. */
  glassActive?: boolean;
  setMode: (mode: ShellMode) => void;
  open: (path: string) => void;
  /** Close a window on behalf of the user, closing its guest toplevel too. */
  closeWindow: (id: string) => boolean;
}
export const WINDOW_CLOSE_REQUEST = "rumahl:window-close-request";

export interface WindowCloseRequest {
  id: string;
  confirm: () => void;
}

export const ShellContext = createContext<ShellContextValue | null>(null);
export function useShell(): ShellContextValue {
  const context = useContext(ShellContext);
  if (!context) throw new Error("Shell context missing");
  return context;
}

/** For components that also render in isolated Storybook/unit-test harnesses. */
export function useOptionalShell(): ShellContextValue | null {
  return useContext(ShellContext);
}

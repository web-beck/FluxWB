import { create } from "zustand";

export type View = "library" | "browse" | "updates" | "sync" | "history" | "settings" | "logs";

interface UiState {
  view: View;
  setView: (view: View) => void;
  instanceQuery: string;
  setInstanceQuery: (q: string) => void;
}

export const useUi = create<UiState>((set) => ({
  view: "library",
  setView: (view) => set({ view }),
  instanceQuery: "",
  setInstanceQuery: (instanceQuery) => set({ instanceQuery }),
}));

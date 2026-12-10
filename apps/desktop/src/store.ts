import { create } from "zustand";
import { persist } from "zustand/middleware";

export type View = "library" | "browse" | "updates" | "sync" | "history" | "settings" | "logs";
export type Dialog = "add" | "scan" | "edit" | null;

interface UiState {
  view: View;
  setView: (view: View) => void;
  instanceQuery: string;
  setInstanceQuery: (q: string) => void;
  selectedInstanceId: number | null;
  selectInstance: (id: number | null) => void;
  dialog: Dialog;
  openDialog: (dialog: Dialog) => void;
}

export const useUi = create<UiState>()(
  persist(
    (set) => ({
      view: "library",
      setView: (view) => set({ view }),
      instanceQuery: "",
      setInstanceQuery: (instanceQuery) => set({ instanceQuery }),
      selectedInstanceId: null,
      selectInstance: (selectedInstanceId) => set({ selectedInstanceId }),
      dialog: null,
      openDialog: (dialog) => set({ dialog }),
    }),
    // Only the selected instance survives a restart.
    { name: "fluxwb-ui", partialize: (s) => ({ selectedInstanceId: s.selectedInstanceId }) },
  ),
);

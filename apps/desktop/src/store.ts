import { create } from "zustand";
import { persist } from "zustand/middleware";

/** Top-level areas of the app, from the navigation rail. */
export type Section =
  "home" | "instances" | "browse" | "skins" | "screenshots" | "friends" | "settings" | "logs";
/** Tabs of the selected instance in the Instances section. */
export type View = "library" | "worlds" | "servers" | "updates" | "sync" | "history" | "console" | "options";
export type Dialog = "add" | "scan" | "edit" | "account" | "create" | "createFirst" | null;

interface UiState {
  section: Section;
  setSection: (section: Section) => void;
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
      section: "instances",
      setSection: (section) => set({ section }),
      view: "library",
      // Opening an instance tab always shows the Instances section.
      setView: (view) => set({ view, section: "instances" }),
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

import { useEffect } from "react";
import { useSettings } from "./hooks/useSettings";
import { useUi, type View } from "./store";
import { Sidebar } from "./components/Sidebar";
import { TopBar } from "./components/TopBar";
import { SettingsView } from "./views/SettingsView";
import { Placeholder } from "./views/Placeholder";

const MILESTONE: Record<Exclude<View, "settings">, number> = {
  library: 3,
  updates: 4,
  history: 4,
  browse: 5,
  sync: 9,
  logs: 10,
};

export default function App() {
  const view = useUi((s) => s.view);
  const theme = useSettings().data?.theme;

  useEffect(() => {
    if (theme) document.documentElement.dataset.theme = theme;
  }, [theme]);

  return (
    <div className="flex h-full">
      <Sidebar />
      <div className="flex min-w-0 flex-1 flex-col">
        <TopBar />
        <main className="flex-1 overflow-y-auto">
          {view === "settings" ? <SettingsView /> : <Placeholder view={view} milestone={MILESTONE[view]} />}
        </main>
      </div>
    </div>
  );
}

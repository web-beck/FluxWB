import { useEffect } from "react";
import { useSettings } from "./hooks/useSettings";
import { useInstances, useSelectedInstance } from "./hooks/useInstances";
import { useUi, type View } from "./store";
import { t } from "./lib/i18n";
import { Sidebar } from "./components/Sidebar";
import { TopBar } from "./components/TopBar";
import { InstanceDialogs } from "./components/InstanceDialogs";
import { Button } from "./components/ui";
import { SettingsView } from "./views/SettingsView";
import { Placeholder } from "./views/Placeholder";
import { LibraryView } from "./views/LibraryView";
import { UpdatesView } from "./views/UpdatesView";
import { HistoryView } from "./views/HistoryView";
import { SyncView } from "./views/SyncView";
import { BrowseView } from "./views/BrowseView";
import { useAutoCheck } from "./hooks/useUpdates";

const MILESTONE: Record<
  Exclude<View, "settings" | "library" | "updates" | "history" | "browse" | "sync">,
  number
> = {
  logs: 10,
};

export default function App() {
  const view = useUi((s) => s.view);
  const theme = useSettings().data?.theme;
  const instances = useInstances().data;
  const instance = useSelectedInstance();
  useAutoCheck();

  useEffect(() => {
    if (theme) document.documentElement.dataset.theme = theme;
  }, [theme]);

  let content;
  if (view === "settings") content = <SettingsView />;
  else if (view !== "logs" && instances?.length === 0) content = <Welcome />;
  else if (view === "logs") content = <Placeholder view={view} milestone={MILESTONE[view]} />;
  else if (!instance) content = <Hint text={t("library.pick")} />;
  else if (view === "library") content = <LibraryView key={instance.id} instance={instance} />;
  else if (view === "updates") content = <UpdatesView key={instance.id} instance={instance} />;
  else if (view === "browse") content = <BrowseView key={instance.id} instance={instance} />;
  else if (view === "history") content = <HistoryView key={instance.id} instance={instance} />;
  else if (view === "sync") content = <SyncView key={instance.id} instance={instance} />;
  else content = <Placeholder view={view} milestone={MILESTONE[view]} />;

  return (
    <div className="flex h-full">
      <Sidebar />
      <div className="flex min-w-0 flex-1 flex-col">
        <TopBar />
        <main className="flex-1 overflow-y-auto">{content}</main>
      </div>
      <InstanceDialogs />
    </div>
  );
}

function Welcome() {
  const openDialog = useUi((s) => s.openDialog);
  return (
    <div className="grid h-full place-items-center p-8">
      <div className="max-w-md text-center">
        <h2 className="text-lg font-semibold">{t("welcome.title")}</h2>
        <p className="mt-2 text-sm text-muted">{t("welcome.body")}</p>
        <div className="mt-5 flex justify-center gap-2">
          <Button variant="primary" onClick={() => openDialog("scan")}>
            {t("welcome.scan")}
          </Button>
          <Button onClick={() => openDialog("add")}>{t("welcome.add")}</Button>
        </div>
      </div>
    </div>
  );
}

function Hint({ text }: { text: string }) {
  return <p className="grid h-full place-items-center p-8 text-sm text-muted">{text}</p>;
}

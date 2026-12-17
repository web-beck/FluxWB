import { useEffect } from "react";
import { useSettings } from "./hooks/useSettings";
import { useInstances, useSelectedInstance } from "./hooks/useInstances";
import { useUi } from "./store";
import { t } from "./lib/i18n";
import { Sidebar } from "./components/Sidebar";
import { NavRail } from "./components/NavRail";
import { TopBar } from "./components/TopBar";
import { InstanceDialogs } from "./components/InstanceDialogs";
import { AddAccountDialog } from "./components/Accounts";
import { CreateInstanceDialog } from "./components/CreateInstanceDialog";
import { CrashDialog } from "./components/CrashDialog";
import { ConfirmDialog } from "./components/ConfirmDialog";
import { Button } from "./components/ui";
import { SettingsView } from "./views/SettingsView";
import { LogsView } from "./views/LogsView";
import { LibraryView } from "./views/LibraryView";
import { UpdatesView } from "./views/UpdatesView";
import { HistoryView } from "./views/HistoryView";
import { SyncView } from "./views/SyncView";
import { BrowseView } from "./views/BrowseView";
import { useAutoCheck } from "./hooks/useUpdates";
import { applyColors } from "./lib/colors";
import { useGameEvents } from "./hooks/useGame";
import { ConsoleView } from "./views/ConsoleView";
import { SkinsView } from "./views/SkinsView";
import { InstanceSettingsView } from "./views/InstanceSettingsView";
import { ServersView } from "./views/ServersView";
import { WorldsView } from "./views/WorldsView";
import { FriendsView } from "./views/FriendsView";
import { UpdateBanner } from "./components/UpdateBanner";
import { useAutoAppUpdate } from "./hooks/useAppUpdate";

export default function App() {
  const view = useUi((s) => s.view);
  const section = useUi((s) => s.section);
  const settings = useSettings().data;
  const theme = settings?.theme;
  const colors = settings?.colors;
  const instances = useInstances().data;
  const instance = useSelectedInstance();
  useAutoCheck();
  useGameEvents();
  useAutoAppUpdate();

  useEffect(() => {
    if (theme) document.documentElement.dataset.theme = theme;
  }, [theme]);
  useEffect(() => {
    if (colors) applyColors(colors);
  }, [colors]);

  // Sections that work on an instance show the instance list and header.
  const withInstances = section === "instances" || section === "browse";
  let content;
  if (section === "settings") content = <SettingsView />;
  else if (section === "logs") content = <LogsView />;
  else if (section === "home") content = <ComingSoon section="home" milestone={9} />;
  else if (section === "skins") content = <SkinsView />;
  else if (section === "friends") content = <FriendsView />;
  else if (instances?.length === 0) content = <Welcome />;
  else if (!instance) content = <Hint text={t("library.pick")} />;
  else if (section === "browse") content = <BrowseView key={instance.id} instance={instance} />;
  else if (view === "library") content = <LibraryView key={instance.id} instance={instance} />;
  else if (view === "updates") content = <UpdatesView key={instance.id} instance={instance} />;
  else if (view === "history") content = <HistoryView key={instance.id} instance={instance} />;
  else if (view === "console") content = <ConsoleView key={instance.id} instance={instance} />;
  else if (view === "worlds") content = <WorldsView key={instance.id} instance={instance} />;
  else if (view === "servers") content = <ServersView key={instance.id} instance={instance} />;
  else if (view === "options") content = <InstanceSettingsView key={instance.id} instance={instance} />;
  else content = <SyncView key={instance.id} instance={instance} />;

  return (
    <div className="flex h-full">
      <NavRail />
      {withInstances && <Sidebar />}
      <div className="flex min-w-0 flex-1 flex-col">
        <UpdateBanner />
        {withInstances && <TopBar />}
        <main className="flex-1 overflow-y-auto">{content}</main>
      </div>
      <InstanceDialogs />
      <AddAccountDialog />
      <CreateInstanceDialog />
      <CrashDialog />
      <ConfirmDialog />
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
        <div className="mt-5 flex flex-wrap justify-center gap-2">
          <Button variant="primary" onClick={() => openDialog("createFirst")}>
            {t("welcome.create")}
          </Button>
          <Button onClick={() => openDialog("scan")}>{t("welcome.scan")}</Button>
          <Button onClick={() => openDialog("add")}>{t("welcome.add")}</Button>
        </div>
      </div>
    </div>
  );
}

/** A section that later milestones fill in. */
function ComingSoon({ section, milestone }: { section: "home"; milestone: number }) {
  return (
    <div className="grid h-full place-items-center p-8">
      <div className="max-w-md text-center">
        <h2 className="text-lg font-semibold">{t(`nav.${section}`)}</h2>
        <p className="mt-2 text-sm text-muted">{t(`soon.${section}`)}</p>
        <p className="mt-1 text-xs text-muted">{t("soon.milestone", { n: milestone })}</p>
      </div>
    </div>
  );
}

function Hint({ text }: { text: string }) {
  return <p className="grid h-full place-items-center p-8 text-sm text-muted">{text}</p>;
}

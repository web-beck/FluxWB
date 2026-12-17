import {
  Boxes,
  Compass,
  Home,
  Images,
  ScrollText,
  Settings,
  Shirt,
  Users,
  type LucideIcon,
} from "lucide-react";
import { t } from "../lib/i18n";
import { useUi, type Section } from "../store";
import { AccountSwitcher } from "./Accounts";

const MAIN: [Section, LucideIcon][] = [
  ["home", Home],
  ["instances", Boxes],
  ["browse", Compass],
  ["skins", Shirt],
  ["screenshots", Images],
  ["friends", Users],
];
const BOTTOM: [Section, LucideIcon][] = [
  ["logs", ScrollText],
  ["settings", Settings],
];

/** The app's top-level sections, as an icon rail on the far left. */
export function NavRail() {
  return (
    <nav
      aria-label={t("nav.main")}
      className="flex w-16 shrink-0 flex-col items-center gap-1 border-r border-line bg-bg py-3"
    >
      <img src="/logo.svg" alt={t("app.name")} className="mb-3 size-7" />
      {MAIN.map(([s, Icon]) => (
        <RailButton key={s} section={s} Icon={Icon} />
      ))}
      <div className="mt-auto flex flex-col gap-1">
        <AccountSwitcher />
        {BOTTOM.map(([s, Icon]) => (
          <RailButton key={s} section={s} Icon={Icon} />
        ))}
      </div>
    </nav>
  );
}

function RailButton({ section, Icon }: { section: Section; Icon: LucideIcon }) {
  const active = useUi((s) => s.section === section);
  const setSection = useUi((s) => s.setSection);
  const label = t(`nav.${section}`);
  return (
    <button
      type="button"
      onClick={() => setSection(section)}
      aria-current={active ? "page" : undefined}
      aria-label={label}
      title={label}
      className={`grid size-11 place-items-center rounded-xl ${
        active ? "bg-raised text-accent" : "text-muted hover:bg-raised/60 hover:text-fg"
      }`}
    >
      <Icon className="size-5" aria-hidden />
    </button>
  );
}

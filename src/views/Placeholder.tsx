import { t } from "../lib/i18n";
import type { View } from "../store";

export function Placeholder({ view, milestone }: { view: View; milestone: number }) {
  return (
    <div className="grid h-full place-items-center p-8 text-center">
      <div>
        <h2 className="text-lg font-semibold">{t("placeholder.title", { view: t(`nav.${view}`) })}</h2>
        <p className="mt-1 text-sm text-muted">{t("placeholder.body", { n: milestone })}</p>
      </div>
    </div>
  );
}

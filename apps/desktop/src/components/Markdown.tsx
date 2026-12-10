import { useMemo, type MouseEvent } from "react";
import { marked } from "marked";
import DOMPurify from "dompurify";
import { openUrl } from "@tauri-apps/plugin-opener";

/**
 * Renders author-written markdown (Modrinth descriptions and changelogs often include HTML).
 * DOMPurify strips scripts, event handlers, forms and frames, and the app's CSP blocks
 * scripts and frames regardless. Links open in the system browser, never inside the app.
 */
export function Markdown({ source, className = "" }: { source: string; className?: string }) {
  const html = useMemo(
    () =>
      DOMPurify.sanitize(marked.parse(source, { async: false, gfm: true }), {
        FORBID_TAGS: ["style", "form", "input", "button", "textarea", "select", "area", "map", "base"],
        FORBID_ATTR: ["style"],
      }),
    [source],
  );

  // Any click on anything with an href (incl. middle-click) is routed here; the webview
  // itself never navigates (the backend also refuses navigation off the app).
  const onClick = (e: MouseEvent<HTMLDivElement>) => {
    const a = (e.target as Element).closest("[href]");
    if (!a) return;
    e.preventDefault();
    const href = a.getAttribute("href") ?? "";
    if (/^https?:\/\//i.test(href)) void openUrl(href);
  };

  // Only routes clicks on links, which are keyboard-focusable themselves (Enter fires click).
  return (
    <div
      className={`markdown ${className}`}
      onClick={onClick}
      onAuxClick={onClick}
      dangerouslySetInnerHTML={{ __html: html }}
    />
  );
}

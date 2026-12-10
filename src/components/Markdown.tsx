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
        FORBID_TAGS: ["style", "form", "input", "button", "textarea", "select"],
        FORBID_ATTR: ["style"],
      }),
    [source],
  );

  const onClick = (e: MouseEvent<HTMLDivElement>) => {
    const a = (e.target as HTMLElement).closest("a");
    if (!a) return;
    e.preventDefault();
    const href = a.getAttribute("href") ?? "";
    if (/^https?:\/\//i.test(href)) void openUrl(href);
  };

  // Only routes clicks on links, which are keyboard-focusable themselves (Enter fires click).
  return (
    <div className={`markdown ${className}`} onClick={onClick} dangerouslySetInnerHTML={{ __html: html }} />
  );
}

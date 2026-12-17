import { useEffect, useMemo, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { open as pickFile, save as pickSave } from "@tauri-apps/plugin-dialog";
import { ask } from "../components/ConfirmDialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import * as skinview3d from "skinview3d";
import { api, type SkinModel, type SkinEntry } from "../lib/api";
import { t, type MessageKey } from "../lib/i18n";
import { useAccounts } from "../components/Accounts";
import { Modal } from "../components/Modal";
import { Button, ErrorText, inputClass } from "../components/ui";
import { SkinEditor, decodeSkin, type EditorStart } from "../components/SkinEditor";
import { template } from "../lib/skinmap";

const ANIMATIONS: { id: string; label: MessageKey; make: () => skinview3d.PlayerAnimation | null }[] = [
  { id: "idle", label: "skins.anim.idle", make: () => new skinview3d.IdleAnimation() },
  { id: "walk", label: "skins.anim.walk", make: () => new skinview3d.WalkingAnimation() },
  { id: "run", label: "skins.anim.run", make: () => new skinview3d.RunningAnimation() },
  { id: "wave", label: "skins.anim.wave", make: () => new skinview3d.WaveAnimation() },
  { id: "crouch", label: "skins.anim.crouch", make: () => new skinview3d.CrouchAnimation() },
  { id: "none", label: "skins.anim.none", make: () => null },
];
const BACKGROUNDS: { id: string; label: MessageKey; color: string | null }[] = [
  { id: "plain", label: "skins.bg.plain", color: "#161920" },
  { id: "grass", label: "skins.bg.grass", color: "#5f8f3e" },
  { id: "night", label: "skins.bg.night", color: "#0d1530" },
  { id: "clear", label: "skins.bg.clear", color: null },
];
const selectClass = "rounded-md border border-line bg-bg px-2 py-1 text-xs";

/** Head-only avatar (face plus hat layer) drawn pixel-sharp from a skin texture. */
async function headPng(dataUrl: string, size = 256): Promise<string> {
  const img = new Image();
  img.src = dataUrl;
  await img.decode();
  const c = document.createElement("canvas");
  c.width = c.height = size;
  const g = c.getContext("2d");
  if (!g) throw new Error("No canvas");
  g.imageSmoothingEnabled = false;
  g.drawImage(img, 8, 8, 8, 8, 0, 0, size, size);
  g.drawImage(img, 40, 8, 8, 8, 0, 0, size, size);
  return c.toDataURL("image/png");
}

async function saveRender(defaultName: string, dataUrl: string) {
  const path = await pickSave({ defaultPath: defaultName, filters: [{ name: "PNG", extensions: ["png"] }] });
  if (path) await api.saveRender(path, dataUrl);
}

/** Skin & Cape Studio: a 3D preview, a local library, and the account's skin and capes. */
export function SkinsView() {
  const qc = useQueryClient();
  const skins = useQuery({ queryKey: ["skins"], queryFn: api.listSkins });
  const account = useAccounts().data?.find((a) => a.active) ?? null;
  const [list, setList] = useState<"library" | "history">("library");
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [adding, setAdding] = useState<"url" | "player" | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [editing, setEditing] = useState<EditorStart | null>(null);

  const all = useMemo(() => skins.data ?? [], [skins.data]);
  const shown = all.filter((s) => s.kind === list);
  const selected = all.find((s) => s.id === selectedId) ?? shown[0] ?? null;
  const refresh = () => void qc.invalidateQueries({ queryKey: ["skins"] });

  const importFile = useMutation({
    mutationFn: async (paths: string[]) => {
      let last: SkinEntry | null = null;
      for (const p of paths) last = await api.importSkinFile(p, "classic");
      return last;
    },
    onSuccess: (s) => {
      refresh();
      if (s) {
        setList("library");
        setSelectedId(s.id);
      }
    },
  });

  // PNGs dropped on the window go into the library.
  const onDrop = useRef<(paths: string[]) => void>(() => undefined);
  useEffect(() => {
    onDrop.current = (paths) => {
      const pngs = paths.filter((p) => p.toLowerCase().endsWith(".png"));
      if (pngs.length > 0) importFile.mutate(pngs);
    };
  });
  useEffect(() => {
    let off: (() => void) | undefined;
    void getCurrentWebview()
      .onDragDropEvent((e) => {
        if (e.payload.type === "drop") onDrop.current(e.payload.paths);
      })
      .then((f) => {
        off = f;
      });
    return () => off?.();
  }, []);

  const apply = useMutation({
    mutationFn: (s: SkinEntry) => api.applySkin(s.id),
    onSuccess: () => {
      setMessage(t("skins.applied", { name: account?.name ?? "" }));
      refresh();
      void qc.invalidateQueries({ queryKey: ["accounts"] });
    },
  });
  const reset = useMutation({
    mutationFn: async () => {
      if (await ask(t("skins.reset.confirm"), { kind: "warning" })) await api.resetSkin();
    },
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["accounts"] }),
  });
  const remove = useMutation({
    mutationFn: (s: SkinEntry) => api.deleteSkin(s.id),
    onSuccess: () => {
      setSelectedId(null);
      refresh();
    },
  });
  const edit = useMutation({
    mutationFn: async (s: SkinEntry | null): Promise<EditorStart> =>
      s
        ? // History entries are saved back as new library skins.
          {
            id: s.kind === "library" ? s.id : null,
            name: s.name,
            model: s.model,
            pixels: await decodeSkin(s.dataUrl),
          }
        : { id: null, name: t("editor.newName"), model: "classic", pixels: template("blank", "classic") },
    onSuccess: setEditing,
  });
  const error = [skins.error, importFile.error, apply.error, reset.error, remove.error, edit.error].find(
    Boolean,
  );

  if (editing)
    return (
      <SkinEditor
        start={editing}
        onClose={() => setEditing(null)}
        onSaved={(s) => {
          refresh();
          setList("library");
          setSelectedId(s.id);
        }}
      />
    );

  return (
    <div className="flex h-full">
      <aside className="flex w-72 shrink-0 flex-col border-r border-line">
        <div className="space-y-2 border-b border-line p-3">
          <div className="flex gap-1">
            <Button
              className="flex-1"
              onClick={() =>
                void pickFile({ multiple: true, filters: [{ name: "PNG", extensions: ["png"] }] }).then(
                  (f) => {
                    const paths = Array.isArray(f) ? f : f ? [f] : [];
                    if (paths.length) importFile.mutate(paths);
                  },
                )
              }
            >
              {t("skins.add.file")}
            </Button>
            <Button className="flex-1" onClick={() => setAdding("url")}>
              {t("skins.add.url")}
            </Button>
            <Button className="flex-1" onClick={() => setAdding("player")}>
              {t("skins.add.player")}
            </Button>
          </div>
          <Button className="w-full" onClick={() => edit.mutate(null)}>
            {t("editor.new")}
          </Button>
          <div role="tablist" className="flex gap-1">
            {(["library", "history"] as const).map((k) => (
              <button
                key={k}
                type="button"
                role="tab"
                aria-selected={list === k}
                onClick={() => setList(k)}
                className={`rounded-md px-3 py-1 text-sm ${list === k ? "bg-raised font-medium" : "text-muted hover:text-fg"}`}
              >
                {t(`skins.list.${k}`)}
              </button>
            ))}
          </div>
        </div>
        <ul className="flex-1 space-y-0.5 overflow-y-auto p-2">
          {shown.length === 0 && <li className="p-3 text-xs text-muted">{t(`skins.empty.${list}`)}</li>}
          {shown.map((s) => (
            <li key={s.id}>
              <button
                type="button"
                onClick={() => setSelectedId(s.id)}
                aria-current={selected?.id === s.id ? "true" : undefined}
                className={`flex w-full items-center gap-2.5 rounded-lg px-2 py-1.5 text-left ${selected?.id === s.id ? "bg-raised" : "hover:bg-raised/60"}`}
              >
                <SkinHead dataUrl={s.dataUrl} />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-sm">{s.name}</span>
                  <span className="block truncate text-xs text-muted">
                    {t(`skins.model.${s.model}`)}
                    {s.tags.length > 0 && ` · ${s.tags.join(", ")}`}
                  </span>
                </span>
              </button>
            </li>
          ))}
        </ul>
      </aside>

      <section className="flex min-w-0 flex-1 flex-col">
        {selected ? (
          <Viewer skin={selected} />
        ) : (
          <p className="grid flex-1 place-items-center p-8 text-sm text-muted">{t("skins.none")}</p>
        )}
      </section>

      <aside className="w-80 shrink-0 space-y-6 overflow-y-auto border-l border-line p-4">
        {error && <ErrorText>{String(error)}</ErrorText>}
        {message && (
          <p role="status" className="rounded-md bg-raised px-3 py-2 text-xs">
            {message}
          </p>
        )}
        {selected && (
          <SkinDetails
            key={selected.id}
            skin={selected}
            onChanged={refresh}
            account={account?.name ?? null}
            applying={apply.isPending}
            onApply={() => apply.mutate(selected)}
            onEdit={() => edit.mutate(selected)}
            onDelete={() => remove.mutate(selected)}
          />
        )}
        <section className="space-y-2">
          <h3 className="text-sm font-semibold">{t("skins.account")}</h3>
          {account ? (
            <>
              <p className="text-xs text-muted">{t("skins.account.hint", { name: account.name })}</p>
              <Button onClick={() => reset.mutate()} disabled={reset.isPending}>
                {t("skins.reset")}
              </Button>
              <Capes />
            </>
          ) : (
            <p className="text-xs text-muted">{t("skins.account.none")}</p>
          )}
        </section>
      </aside>

      <AddDialog
        mode={adding}
        onClose={() => setAdding(null)}
        onAdded={(s) => {
          setAdding(null);
          refresh();
          setList("library");
          setSelectedId(s.id);
        }}
      />
    </div>
  );
}

function SkinHead({ dataUrl }: { dataUrl: string }) {
  const k = 4;
  const layer = (x: number) => ({
    backgroundImage: `url("${dataUrl}")`,
    backgroundSize: `${64 * k}px ${64 * k}px`,
    backgroundPosition: `-${x * k}px -${8 * k}px`,
    imageRendering: "pixelated" as const,
  });
  return (
    <span aria-hidden className="relative size-8 shrink-0 overflow-hidden rounded-md">
      <span className="absolute inset-0" style={layer(8)} />
      <span className="absolute inset-0" style={layer(40)} />
    </span>
  );
}

/** The 3D preview with animation, layer, model and background controls, and PNG export. */
function Viewer({ skin }: { skin: SkinEntry }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const viewer = useRef<skinview3d.SkinViewer | null>(null);
  const [anim, setAnim] = useState("idle");
  const [spin, setSpin] = useState(true);
  const [outer, setOuter] = useState(true);
  const [bg, setBg] = useState("plain");

  useEffect(() => {
    if (!canvas.current || !box.current) return;
    const v = new skinview3d.SkinViewer({
      canvas: canvas.current,
      width: box.current.clientWidth,
      height: box.current.clientHeight,
      preserveDrawingBuffer: true,
      zoom: 0.85,
    });
    viewer.current = v;
    const resize = new ResizeObserver(() => {
      if (box.current) v.setSize(box.current.clientWidth, box.current.clientHeight);
    });
    resize.observe(box.current);
    return () => {
      resize.disconnect();
      v.dispose();
      viewer.current = null;
    };
  }, []);

  useEffect(() => {
    void viewer.current?.loadSkin(skin.dataUrl, { model: skin.model === "slim" ? "slim" : "default" });
  }, [skin.dataUrl, skin.model]);
  useEffect(() => {
    const v = viewer.current;
    if (!v) return;
    v.animation = ANIMATIONS.find((a) => a.id === anim)?.make() ?? null;
    v.autoRotate = spin;
    v.playerObject.skin.setOuterLayerVisible(outer);
    const color = BACKGROUNDS.find((b) => b.id === bg)?.color ?? null;
    v.background = color;
  }, [anim, spin, outer, bg]);

  const fileName = skin.name.replace(/[^\w.-]+/g, "_") || "skin";
  return (
    <>
      <div className="flex flex-wrap items-center gap-3 border-b border-line px-4 py-2 text-xs">
        <label className="flex items-center gap-1.5">
          {t("skins.animation")}
          <select value={anim} onChange={(e) => setAnim(e.target.value)} className={selectClass}>
            {ANIMATIONS.map((a) => (
              <option key={a.id} value={a.id}>
                {t(a.label)}
              </option>
            ))}
          </select>
        </label>
        <label className="flex items-center gap-1.5">
          <input
            type="checkbox"
            className="accent-accent"
            checked={spin}
            onChange={(e) => setSpin(e.target.checked)}
          />
          {t("skins.spin")}
        </label>
        <label className="flex items-center gap-1.5">
          <input
            type="checkbox"
            className="accent-accent"
            checked={outer}
            onChange={(e) => setOuter(e.target.checked)}
          />
          {t("skins.outer")}
        </label>
        <label className="flex items-center gap-1.5">
          {t("skins.background")}
          <select value={bg} onChange={(e) => setBg(e.target.value)} className={selectClass}>
            {BACKGROUNDS.map((b) => (
              <option key={b.id} value={b.id}>
                {t(b.label)}
              </option>
            ))}
          </select>
        </label>
        <span className="ml-auto flex gap-1">
          <Button
            onClick={() => {
              const url = viewer.current?.canvas.toDataURL("image/png");
              if (url) void saveRender(`${fileName}-render.png`, url);
            }}
          >
            {t("skins.export.render")}
          </Button>
          <Button
            onClick={() => void headPng(skin.dataUrl).then((u) => saveRender(`${fileName}-head.png`, u))}
          >
            {t("skins.export.head")}
          </Button>
        </span>
      </div>
      <div ref={box} className="min-h-0 flex-1">
        <canvas ref={canvas} aria-label={t("skins.preview", { name: skin.name })} />
      </div>
    </>
  );
}

function SkinDetails({
  skin,
  account,
  applying,
  onApply,
  onDelete,
  onEdit,
  onChanged,
}: {
  skin: SkinEntry;
  account: string | null;
  applying: boolean;
  onApply: () => void;
  onDelete: () => void;
  onEdit: () => void;
  onChanged: () => void;
}) {
  const [name, setName] = useState(skin.name);
  const [tags, setTags] = useState(skin.tags.join(", "));
  const update = useMutation({
    mutationFn: (model: SkinModel) =>
      api.updateSkin(
        skin.id,
        name,
        model,
        tags
          .split(",")
          .map((x) => x.trim())
          .filter(Boolean),
      ),
    onSuccess: onChanged,
  });
  return (
    <section className="space-y-3">
      <label className="block text-xs text-muted">
        {t("skins.name")}
        <input
          value={name}
          onChange={(e) => setName(e.target.value)}
          onBlur={() => update.mutate(skin.model)}
          className={`${inputClass} mt-1`}
        />
      </label>
      <label className="block text-xs text-muted">
        {t("skins.tags")}
        <input
          value={tags}
          onChange={(e) => setTags(e.target.value)}
          onBlur={() => update.mutate(skin.model)}
          placeholder="pvp, winter"
          className={`${inputClass} mt-1`}
        />
      </label>
      <div role="radiogroup" aria-label={t("skins.model")} className="flex gap-1">
        {(["classic", "slim"] as const).map((m) => (
          <button
            key={m}
            type="button"
            role="radio"
            aria-checked={skin.model === m}
            onClick={() => update.mutate(m)}
            className={`flex-1 rounded-md px-3 py-1.5 text-xs ${skin.model === m ? "bg-raised font-medium" : "text-muted hover:text-fg"}`}
          >
            {t(`skins.model.${m}`)}
          </button>
        ))}
      </div>
      <div className="flex gap-2">
        <Button variant="primary" className="flex-1" disabled={!account || applying} onClick={onApply}>
          {account ? t("skins.apply", { name: account }) : t("skins.apply.signin")}
        </Button>
        <Button onClick={onEdit}>{t("editor.edit")}</Button>
        <Button variant="danger" onClick={onDelete}>
          {t("skins.delete")}
        </Button>
      </div>
      {update.error && <ErrorText>{String(update.error)}</ErrorText>}
    </section>
  );
}

/** The account's official capes: equip one or hide them. */
function Capes() {
  const qc = useQueryClient();
  const capes = useQuery({ queryKey: ["capes"], queryFn: api.accountCapes, retry: false });
  const set = useMutation({
    mutationFn: (id: string | null) => api.setCape(id),
    onSuccess: (list) => qc.setQueryData(["capes"], list),
  });
  return (
    <div className="space-y-2 pt-2">
      <h4 className="text-xs font-semibold">{t("skins.capes")}</h4>
      <p className="text-xs text-muted">{t("skins.capes.honest")}</p>
      {capes.error && <ErrorText>{String(capes.error)}</ErrorText>}
      {capes.data?.length === 0 && <p className="text-xs text-muted">{t("skins.capes.none")}</p>}
      <ul className="space-y-1">
        {capes.data?.map((c) => (
          <li key={c.id} className="flex items-center gap-3 text-sm">
            {/* The cape's front: 10×16 at (1,1) of the 64×32 texture; percentages fit any texture scale. */}
            <span
              aria-hidden
              className={`h-12 w-[30px] shrink-0 rounded-sm bg-raised ${c.active ? "ring-2 ring-accent" : ""}`}
              style={{
                backgroundImage: `url("${c.url}")`,
                backgroundSize: "640% 200%",
                backgroundPosition: `${100 / 54}% ${100 / 16}%`,
                imageRendering: "pixelated",
              }}
            />
            <span className="min-w-0 flex-1 truncate">{c.alias}</span>
            {c.active ? (
              <Button onClick={() => set.mutate(null)} disabled={set.isPending}>
                {t("skins.capes.hide")}
              </Button>
            ) : (
              <Button onClick={() => set.mutate(c.id)} disabled={set.isPending}>
                {t("skins.capes.equip")}
              </Button>
            )}
          </li>
        ))}
      </ul>
      {set.error && <ErrorText>{String(set.error)}</ErrorText>}
    </div>
  );
}

function AddDialog({
  mode,
  onClose,
  onAdded,
}: {
  mode: "url" | "player" | null;
  onClose: () => void;
  onAdded: (s: SkinEntry) => void;
}) {
  const [value, setValue] = useState("");
  const [model, setModel] = useState<SkinModel>("classic");
  const add = useMutation({
    mutationFn: () => (mode === "player" ? api.importSkinPlayer(value) : api.importSkinUrl(value, model)),
    onSuccess: (s) => {
      setValue("");
      onAdded(s);
    },
  });
  return (
    <Modal
      open={mode !== null}
      onClose={onClose}
      title={t(mode === "player" ? "skins.add.player.title" : "skins.add.url.title")}
    >
      <form
        className="space-y-3 text-sm"
        onSubmit={(e) => {
          e.preventDefault();
          add.mutate();
        }}
      >
        <input
          required
          autoFocus
          value={value}
          onChange={(e) => setValue(e.target.value)}
          placeholder={mode === "player" ? "Notch" : "https://…/skin.png"}
          aria-label={t(mode === "player" ? "skins.add.player.label" : "skins.add.url.label")}
          className={inputClass}
        />
        {mode === "url" && (
          <select
            value={model}
            onChange={(e) => setModel(e.target.value as SkinModel)}
            className={selectClass}
          >
            <option value="classic">{t("skins.model.classic")}</option>
            <option value="slim">{t("skins.model.slim")}</option>
          </select>
        )}
        {mode === "player" && <p className="text-xs text-muted">{t("skins.add.player.hint")}</p>}
        {add.error && <ErrorText>{String(add.error)}</ErrorText>}
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>{t("action.cancel")}</Button>
          <Button variant="primary" type="submit" disabled={add.isPending}>
            {t("skins.add.go")}
          </Button>
        </div>
      </form>
    </Modal>
  );
}

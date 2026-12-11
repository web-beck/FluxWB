import { useEffect, useMemo, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ask } from "@tauri-apps/plugin-dialog";
import * as skinview3d from "skinview3d";
import { Raycaster, Vector2, type Object3D } from "three";
import {
  Eraser,
  Moon,
  PaintBucket,
  Pencil,
  Pipette,
  Redo2,
  Slash,
  Sparkles,
  Square,
  Sun,
  Trash2,
  Undo2,
  type LucideIcon,
} from "lucide-react";
import { api, type SkinEntry, type SkinModel, type SkinPalette } from "../lib/api";
import { t, type MessageKey } from "../lib/i18n";
import { Button, ErrorText, IconButton, inputClass } from "./ui";
import {
  FACES,
  PARTS,
  convertArms,
  faceRect,
  groupOf,
  locate,
  mirrorPixel,
  template,
  type Layer,
  type MirrorGroup,
  type Part,
} from "../lib/skinmap";
import {
  extractPalette,
  fillRegion,
  getPx,
  hexToRgba,
  line,
  noise,
  rectOutline,
  rgbaToHex,
  setPx,
  shade,
} from "../lib/skinpaint";

type Tool = "pencil" | "eraser" | "fill" | "picker" | "line" | "rect" | "darken" | "lighten" | "noise";
const TOOLS: { id: Tool; icon: LucideIcon; key: string }[] = [
  { id: "pencil", icon: Pencil, key: "b" },
  { id: "eraser", icon: Eraser, key: "e" },
  { id: "fill", icon: PaintBucket, key: "g" },
  { id: "picker", icon: Pipette, key: "i" },
  { id: "line", icon: Slash, key: "l" },
  { id: "rect", icon: Square, key: "r" },
  { id: "darken", icon: Moon, key: "d" },
  { id: "lighten", icon: Sun, key: "h" },
  { id: "noise", icon: Sparkles, key: "n" },
];
const GROUPS: MirrorGroup[] = ["arms", "legs", "head", "body"];
const SCALE = 8;
const HISTORY = 100;

interface Snapshot {
  px: Uint8ClampedArray;
  model: SkinModel;
}
export interface EditorStart {
  /** The library skin being edited; null saves a new one. */
  id: number | null;
  name: string;
  model: SkinModel;
  pixels: Uint8ClampedArray;
}

/** A skin's RGBA pixels from its PNG data URL. */
export async function decodeSkin(dataUrl: string): Promise<Uint8ClampedArray> {
  const img = new Image();
  img.src = dataUrl;
  await img.decode();
  const c = document.createElement("canvas");
  c.width = c.height = 64;
  const g = c.getContext("2d");
  if (!g) throw new Error("No canvas");
  g.drawImage(img, 0, 0);
  return g.getImageData(0, 0, 64, 64).data;
}

function toCanvas(px: Uint8ClampedArray): HTMLCanvasElement {
  const c = document.createElement("canvas");
  c.width = c.height = 64;
  c.getContext("2d")?.putImageData(new ImageData(new Uint8ClampedArray(px), 64, 64), 0, 0);
  return c;
}

function visible(o: Object3D | null): boolean {
  for (; o; o = o.parent) if (!o.visible) return false;
  return true;
}

/** The pixel editor: paint on the flat texture or on the 3D model. */
export function SkinEditor({
  start,
  onClose,
  onSaved,
}: {
  start: EditorStart;
  onClose: () => void;
  onSaved: (s: SkinEntry) => void;
}) {
  const qc = useQueryClient();
  // The live buffer that strokes write into, and a copy of it for rendering.
  const px = useRef<Uint8ClampedArray>(new Uint8ClampedArray(start.pixels));
  const [pixels, setPixels] = useState<Uint8ClampedArray>(start.pixels);
  const [history, setHistory] = useState({ undo: 0, redo: 0 });
  const [id, setId] = useState(start.id);
  const [name, setName] = useState(start.name);
  const [model, setModel] = useState(start.model);
  const [tool, setTool] = useState<Tool>("pencil");
  const [color, setColor] = useState("#3a7bd5");
  const [layer, setLayer] = useState<Layer>("base");
  const [showOverlay, setShowOverlay] = useState(true);
  const [hidden, setHidden] = useState<Set<Part>>(new Set());
  const [mirror, setMirror] = useState<Set<MirrorGroup>>(new Set());
  const [grid, setGrid] = useState(true);
  const [guide, setGuide] = useState(false);
  const [recent, setRecent] = useState<string[]>([]);
  const [preview, setPreview] = useState<[number, number][] | null>(null);
  const [dirty, setDirty] = useState(false);
  const undo = useRef<Snapshot[]>([]);
  const redo = useRef<Snapshot[]>([]);
  // The current stroke: the last pointer pixel, pixels already shaded, and a line/rect start.
  const last = useRef<[number, number] | null>(null);
  const touched = useRef(new Set<number>());
  const shapeStart = useRef<[number, number] | null>(null);

  const canvas2d = useRef<HTMLCanvasElement>(null);
  const canvas3d = useRef<HTMLCanvasElement>(null);
  const box3d = useRef<HTMLDivElement>(null);
  const viewer = useRef<skinview3d.SkinViewer | null>(null);

  const changed = () => {
    setDirty(true);
    setPixels(new Uint8ClampedArray(px.current));
    setHistory({ undo: undo.current.length, redo: redo.current.length });
  };
  const snapshot = (): Snapshot => ({ px: new Uint8ClampedArray(px.current), model });
  const remember = () => {
    undo.current = [...undo.current.slice(-(HISTORY - 1)), snapshot()];
    redo.current = [];
  };
  const restore = (from: React.RefObject<Snapshot[]>, to: React.RefObject<Snapshot[]>) => {
    const s = from.current.pop();
    if (!s) return;
    to.current.push(snapshot());
    px.current = s.px;
    setModel(s.model);
    changed();
  };
  const addRecent = (hex: string) => setRecent((r) => [hex, ...r.filter((c) => c !== hex)].slice(0, 16));

  const canPaint = (x: number, y: number) => {
    const s = locate(x, y, model);
    return !!s && s.layer === layer && !hidden.has(s.part);
  };
  const withMirror = (points: [number, number][]) => {
    const out = [...points];
    for (const [x, y] of points) {
      const s = locate(x, y, model);
      const m = s && mirror.has(groupOf(s.part)) ? mirrorPixel(x, y, model) : null;
      if (m) out.push(m);
    }
    return out;
  };

  /** Applies the current tool to some pixels (and their mirror images). */
  const apply = (points: [number, number][], as: Tool = tool) => {
    const p = px.current;
    const rgba = hexToRgba(color);
    let targets = withMirror(points);
    if (as === "fill")
      targets = targets.flatMap(([x, y]) => (canPaint(x, y) ? fillRegion(p, x, y, model) : []));
    for (const [x, y] of targets) {
      if (!canPaint(x, y)) continue;
      const k = y * 64 + x;
      const cur = getPx(p, x, y);
      if (as === "pencil" || as === "fill" || as === "line" || as === "rect") setPx(p, x, y, rgba);
      // The base layer is always opaque in game, so only the overlay can be erased.
      else if (as === "eraser" && layer === "overlay") setPx(p, x, y, [0, 0, 0, 0]);
      else if (
        (as === "darken" || as === "lighten" || as === "noise") &&
        cur[3] > 0 &&
        !touched.current.has(k)
      ) {
        touched.current.add(k);
        setPx(
          p,
          x,
          y,
          as === "noise" ? noise(cur, Math.random()) : shade(cur, as === "lighten" ? 0.12 : -0.12),
        );
      }
    }
    if (as === "pencil" || as === "fill" || as === "line" || as === "rect") addRecent(color);
    changed();
  };

  const pick = (x: number, y: number) => {
    const c = getPx(px.current, x, y);
    if (c[3] > 0) setColor(rgbaToHex(c));
  };

  const shapePoints = (a: [number, number], b: [number, number]) =>
    tool === "line" ? line(a[0], a[1], b[0], b[1]) : rectOutline(a[0], a[1], b[0], b[1]);

  const down = (p: [number, number], flat: boolean) => {
    if (tool === "picker") return pick(...p);
    if (flat && (tool === "line" || tool === "rect")) {
      shapeStart.current = p;
      setPreview([p]);
      return;
    }
    remember();
    touched.current = new Set();
    last.current = p;
    // On the model, lines and rectangles paint like the pencil.
    apply([p], tool === "line" || tool === "rect" ? "pencil" : tool);
  };
  const move = (p: [number, number]) => {
    if (shapeStart.current) return setPreview(shapePoints(shapeStart.current, p));
    if (!last.current || tool === "fill") return;
    if (p[0] === last.current[0] && p[1] === last.current[1]) return;
    apply(
      line(last.current[0], last.current[1], p[0], p[1]),
      tool === "line" || tool === "rect" ? "pencil" : tool,
    );
    last.current = p;
  };
  const up = () => {
    if (shapeStart.current && preview) {
      remember();
      apply(preview);
    }
    shapeStart.current = null;
    last.current = null;
    setPreview(null);
  };
  // The 3D listeners are set up once, so they call the latest handlers through a ref.
  const handlers = useRef({ down, move, up, layer });
  useEffect(() => {
    handlers.current = { down, move, up, layer };
  });

  // ---- 2D canvas ----
  useEffect(() => {
    const c = canvas2d.current;
    const g = c?.getContext("2d");
    if (!c || !g) return;
    const n = 64 * SCALE;
    c.width = c.height = n;
    g.imageSmoothingEnabled = false;
    for (let y = 0; y < 64; y++)
      for (let x = 0; x < 64; x++) {
        g.fillStyle = (x + y) % 2 ? "#2b2f38" : "#363a44";
        g.fillRect(x * SCALE, y * SCALE, SCALE, SCALE);
      }
    g.drawImage(toCanvas(pixels), 0, 0, n, n);
    g.fillStyle = "rgba(10, 12, 16, 0.62)";
    for (let y = 0; y < 64; y++)
      for (let x = 0; x < 64; x++) if (!canPaint(x, y)) g.fillRect(x * SCALE, y * SCALE, SCALE, SCALE);
    if (preview) {
      g.fillStyle = color;
      for (const [x, y] of withMirror(preview))
        if (canPaint(x, y)) g.fillRect(x * SCALE, y * SCALE, SCALE, SCALE);
    }
    if (grid) {
      g.strokeStyle = "rgba(255, 255, 255, 0.07)";
      g.lineWidth = 1;
      g.beginPath();
      for (let i = 1; i < 64; i++) {
        g.moveTo(i * SCALE + 0.5, 0);
        g.lineTo(i * SCALE + 0.5, n);
        g.moveTo(0, i * SCALE + 0.5);
        g.lineTo(n, i * SCALE + 0.5);
      }
      g.stroke();
    }
    if (guide) {
      g.strokeStyle = "rgba(240, 164, 58, 0.9)";
      g.fillStyle = "rgba(255, 255, 255, 0.85)";
      g.font = "9px system-ui";
      for (const part of PARTS)
        for (const face of FACES) {
          const r = faceRect(part, layer, face, model);
          g.strokeRect(r.x * SCALE + 0.5, r.y * SCALE + 0.5, r.w * SCALE - 1, r.h * SCALE - 1);
          if (face === "front") g.fillText(t(`skins.part.${part}`), r.x * SCALE + 2, r.y * SCALE + 10);
        }
    }
    // canPaint and withMirror only change with the state listed here.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pixels, preview, grid, guide, layer, hidden, model, mirror, color]);

  const pixelAt = (e: React.PointerEvent<HTMLCanvasElement>): [number, number] => {
    const r = e.currentTarget.getBoundingClientRect();
    const x = Math.floor(((e.clientX - r.left) / r.width) * 64);
    const y = Math.floor(((e.clientY - r.top) / r.height) * 64);
    return [Math.max(0, Math.min(63, x)), Math.max(0, Math.min(63, y))];
  };

  // ---- 3D model ----
  useEffect(() => {
    const box = box3d.current;
    if (!canvas3d.current || !box) return;
    const v = new skinview3d.SkinViewer({
      canvas: canvas3d.current,
      width: box.clientWidth,
      height: box.clientHeight,
      zoom: 0.8,
    });
    v.animation = null;
    viewer.current = v;
    const resize = new ResizeObserver(() => v.setSize(box.clientWidth, box.clientHeight));
    resize.observe(box);

    const ray = new Raycaster();
    const hit = (e: PointerEvent): [number, number] | null => {
      const r = v.canvas.getBoundingClientRect();
      ray.setFromCamera(
        new Vector2(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1),
        v.camera,
      );
      const skin = v.playerObject.skin;
      const outer = new Set(PARTS.map((p) => skin[p].outerLayer));
      for (const h of ray.intersectObject(skin, true)) {
        if (!h.uv || !visible(h.object)) continue;
        let o: Object3D | null = h.object;
        while (o && !outer.has(o)) o = o.parent;
        // Painting the base layer reaches through the overlay.
        if (!!o !== (handlers.current.layer === "overlay")) continue;
        return [Math.min(63, Math.floor(h.uv.x * 64)), Math.min(63, Math.floor((1 - h.uv.y) * 64))];
      }
      return null;
    };
    let painting = false;
    const onDown = (e: PointerEvent) => {
      if (e.button !== 0) return;
      const p = hit(e);
      if (!p) return; // off the model: let the camera rotate
      e.stopPropagation();
      box.setPointerCapture(e.pointerId);
      painting = true;
      handlers.current.down(p, false);
    };
    const onMove = (e: PointerEvent) => {
      if (!painting) return;
      const p = hit(e);
      if (p) handlers.current.move(p);
    };
    const onUp = () => {
      if (painting) handlers.current.up();
      painting = false;
    };
    box.addEventListener("pointerdown", onDown, { capture: true });
    box.addEventListener("pointermove", onMove);
    box.addEventListener("pointerup", onUp);
    return () => {
      box.removeEventListener("pointerdown", onDown, { capture: true });
      box.removeEventListener("pointermove", onMove);
      box.removeEventListener("pointerup", onUp);
      resize.disconnect();
      v.dispose();
      viewer.current = null;
    };
  }, []);

  useEffect(() => {
    const v = viewer.current;
    if (!v) return;
    v.loadSkin(toCanvas(pixels), { model: model === "slim" ? "slim" : "default" });
    const skin = v.playerObject.skin;
    skin.setOuterLayerVisible(showOverlay || layer === "overlay");
    for (const p of PARTS) skin[p].visible = !hidden.has(p);
  }, [pixels, model, showOverlay, layer, hidden]);

  // ---- Saving and palettes ----
  const save = useMutation({
    mutationFn: (copy: boolean) =>
      api.saveSkinEdit(copy ? null : id, name, model, toCanvas(pixels).toDataURL("image/png")),
    onSuccess: (s) => {
      setId(s.id);
      setDirty(false);
      onSaved(s);
    },
  });
  const palettes = useQuery({ queryKey: ["skinPalettes"], queryFn: api.skinPalettes });
  const setPalettes = useMutation({
    mutationFn: (list: SkinPalette[]) => api.saveSkinPalettes(list),
    onSuccess: (list) => qc.setQueryData(["skinPalettes"], list),
  });
  const fromSkin = useMemo(() => extractPalette(pixels), [pixels]);

  // ---- Keyboard shortcuts ----
  const keys = useRef<(e: KeyboardEvent) => void>(() => undefined);
  const onKey = (e: KeyboardEvent) => {
    // Typing in a text box isn't a shortcut; checkboxes and the color picker don't take letters.
    const el = e.target;
    if (el instanceof HTMLTextAreaElement) return;
    if (el instanceof HTMLInputElement && !["checkbox", "color", "radio"].includes(el.type)) return;
    const k = e.key.toLowerCase();
    if ((e.ctrlKey || e.metaKey) && k === "z") restore(e.shiftKey ? redo : undo, e.shiftKey ? undo : redo);
    else if ((e.ctrlKey || e.metaKey) && k === "y") restore(redo, undo);
    else if ((e.ctrlKey || e.metaKey) && k === "s") save.mutate(false);
    else if (e.ctrlKey || e.metaKey || e.altKey) return;
    else if (k === "m") setMirror((m) => (m.size ? new Set() : new Set(GROUPS)));
    else if (k === "o") setLayer((l) => (l === "base" ? "overlay" : "base"));
    else {
      const found = TOOLS.find((x) => x.key === k);
      if (!found) return;
      setTool(found.id);
    }
    e.preventDefault();
  };
  useEffect(() => {
    keys.current = onKey;
  });
  useEffect(() => {
    const f = (e: KeyboardEvent) => keys.current(e);
    window.addEventListener("keydown", f);
    return () => window.removeEventListener("keydown", f);
  }, []);

  const close = async () => {
    if (!dirty || (await ask(t("editor.discard"), { kind: "warning" }))) onClose();
  };
  const toggle = <T,>(set: Set<T>, v: T) => {
    const next = new Set(set);
    if (!next.delete(v)) next.add(v);
    return next;
  };

  return (
    <div className="flex h-full flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-2">
        <input
          value={name}
          onChange={(e) => setName(e.target.value)}
          aria-label={t("skins.name")}
          className={`${inputClass} max-w-56`}
        />
        <IconButton label={t("editor.undo")} disabled={!history.undo} onClick={() => restore(undo, redo)}>
          <Undo2 className="size-4" aria-hidden />
        </IconButton>
        <IconButton label={t("editor.redo")} disabled={!history.redo} onClick={() => restore(redo, undo)}>
          <Redo2 className="size-4" aria-hidden />
        </IconButton>
        {dirty && <span className="text-xs text-muted">{t("editor.unsaved")}</span>}
        <span className="ml-auto flex gap-2">
          {save.error && <ErrorText>{String(save.error)}</ErrorText>}
          <Button variant="primary" disabled={save.isPending} onClick={() => save.mutate(false)}>
            {t(id === null ? "editor.saveNew" : "editor.save")}
          </Button>
          {id !== null && (
            <Button disabled={save.isPending} onClick={() => save.mutate(true)}>
              {t("editor.saveCopy")}
            </Button>
          )}
          <Button onClick={() => void close()}>{t("editor.done")}</Button>
        </span>
      </div>

      <div className="flex min-h-0 flex-1">
        <div
          role="toolbar"
          aria-label={t("editor.tools")}
          className="flex flex-col gap-1 border-r border-line p-2"
        >
          {TOOLS.map(({ id: tid, icon: Icon, key }) => (
            <button
              key={tid}
              type="button"
              aria-pressed={tool === tid}
              title={`${t(`editor.tool.${tid}`)} (${key.toUpperCase()})`}
              aria-label={t(`editor.tool.${tid}`)}
              onClick={() => setTool(tid)}
              className={`rounded-md p-2 ${tool === tid ? "bg-accent text-accent-fg" : "text-muted hover:bg-raised hover:text-fg"}`}
            >
              <Icon className="size-4" aria-hidden />
            </button>
          ))}
        </div>

        <div className="grid min-w-0 flex-1 grid-cols-2 gap-4 overflow-auto p-4">
          <div className="flex min-w-0 flex-col gap-2">
            <canvas
              ref={canvas2d}
              aria-label={t("editor.texture")}
              className="aspect-square w-full max-w-[512px] cursor-crosshair rounded-md [image-rendering:pixelated]"
              onPointerDown={(e) => {
                if (e.button !== 0) return;
                e.currentTarget.setPointerCapture(e.pointerId);
                down(pixelAt(e), true);
              }}
              onPointerMove={(e) => {
                if (e.buttons & 1) move(pixelAt(e));
              }}
              onPointerUp={up}
            />
            <div className="flex flex-wrap gap-3 text-xs">
              <Check checked={grid} onChange={setGrid} label="editor.grid" />
              <Check checked={guide} onChange={setGuide} label="editor.guide" />
            </div>
            {tool === "eraser" && layer === "base" && (
              <p className="text-xs text-muted">{t("editor.eraseBase")}</p>
            )}
          </div>
          <div ref={box3d} className="relative min-h-80 overflow-hidden rounded-md bg-surface">
            <canvas ref={canvas3d} aria-label={t("editor.model")} />
            <p className="pointer-events-none absolute bottom-2 left-2 text-[11px] text-muted">
              {t("editor.modelHint")}
            </p>
          </div>
        </div>

        <aside className="w-72 shrink-0 space-y-5 overflow-y-auto border-l border-line p-4 text-sm">
          <Group title="editor.color">
            <div className="flex items-center gap-2">
              <input
                type="color"
                value={color}
                onChange={(e) => setColor(e.target.value)}
                aria-label={t("editor.color")}
                className="size-8 cursor-pointer rounded border-0 bg-transparent p-0"
              />
              <code className="text-xs text-muted">{color}</code>
            </div>
            <Swatches title="editor.recent" colors={recent} onPick={setColor} />
            <Swatches title="editor.fromSkin" colors={fromSkin} onPick={setColor} />
          </Group>

          <Group title="editor.palettes">
            {palettes.data?.length === 0 && <p className="text-xs text-muted">{t("editor.palettes.none")}</p>}
            {palettes.data?.map((p, i) => (
              <div key={`${p.name}-${i}`} className="space-y-1">
                <div className="flex items-center justify-between text-xs">
                  <span className="truncate">{p.name}</span>
                  <IconButton
                    label={t("editor.palettes.delete", { name: p.name })}
                    onClick={() => setPalettes.mutate(palettes.data.filter((_, j) => j !== i))}
                  >
                    <Trash2 className="size-3.5" aria-hidden />
                  </IconButton>
                </div>
                <Swatches colors={p.colors} onPick={setColor} />
              </div>
            ))}
            <div className="flex gap-1">
              <Button
                disabled={recent.length === 0}
                onClick={() =>
                  setPalettes.mutate([
                    ...(palettes.data ?? []),
                    {
                      name: t("editor.palettes.name", { n: (palettes.data?.length ?? 0) + 1 }),
                      colors: recent,
                    },
                  ])
                }
              >
                {t("editor.palettes.saveRecent")}
              </Button>
              <Button
                onClick={() =>
                  setPalettes.mutate([
                    ...(palettes.data ?? []),
                    { name: name.slice(0, 32), colors: fromSkin },
                  ])
                }
              >
                {t("editor.palettes.saveSkin")}
              </Button>
            </div>
            {setPalettes.error && <ErrorText>{String(setPalettes.error)}</ErrorText>}
          </Group>

          <Group title="editor.layer">
            <Segmented
              value={layer}
              options={["base", "overlay"] as const}
              label={(l) => t(`editor.layer.${l}`)}
              onChange={setLayer}
            />
            <Check
              checked={showOverlay || layer === "overlay"}
              disabled={layer === "overlay"}
              onChange={setShowOverlay}
              label="editor.showOverlay"
            />
          </Group>

          <Group title="editor.mirror" hint="editor.mirror.hint">
            <div className="grid grid-cols-2 gap-1">
              {GROUPS.map((g) => (
                <Check
                  key={g}
                  checked={mirror.has(g)}
                  onChange={() => setMirror((m) => toggle(m, g))}
                  label={`editor.mirror.${g}`}
                />
              ))}
            </div>
          </Group>

          <Group title="editor.parts">
            <div className="grid grid-cols-2 gap-1">
              {PARTS.map((p) => (
                <Check
                  key={p}
                  checked={!hidden.has(p)}
                  onChange={() => setHidden((h) => toggle(h, p))}
                  label={`skins.part.${p}`}
                />
              ))}
            </div>
          </Group>

          <Group title="editor.model">
            <p className="text-xs text-muted">{t(`skins.model.${model}`)}</p>
            <Button
              onClick={() => {
                remember();
                const to = model === "slim" ? "classic" : "slim";
                px.current = convertArms(px.current, model, to);
                setModel(to);
                changed();
              }}
            >
              {t(model === "slim" ? "editor.toClassic" : "editor.toSlim")}
            </Button>
          </Group>

          <Group title="editor.templates" hint="editor.templates.hint">
            <div className="flex gap-1">
              {(["blank", "outline"] as const).map((k) => (
                <Button
                  key={k}
                  onClick={() => {
                    remember();
                    px.current = template(k, model);
                    changed();
                  }}
                >
                  {t(`editor.template.${k}`)}
                </Button>
              ))}
            </div>
          </Group>
          <p className="text-[11px] text-muted">{t("editor.shortcuts")}</p>
        </aside>
      </div>
    </div>
  );
}

function Group({
  title,
  hint,
  children,
}: {
  title: MessageKey;
  hint?: MessageKey;
  children: React.ReactNode;
}) {
  return (
    <section className="space-y-2">
      <h3 className="text-xs font-semibold tracking-wide text-muted uppercase">{t(title)}</h3>
      {hint && <p className="text-xs text-muted">{t(hint)}</p>}
      {children}
    </section>
  );
}

function Check({
  checked,
  onChange,
  label,
  disabled,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label: MessageKey;
  disabled?: boolean;
}) {
  return (
    <label className="flex items-center gap-1.5 text-xs">
      <input
        type="checkbox"
        className="accent-accent"
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
      />
      {t(label)}
    </label>
  );
}

function Segmented<T extends string>({
  value,
  options,
  label,
  onChange,
}: {
  value: T;
  options: readonly T[];
  label: (v: T) => string;
  onChange: (v: T) => void;
}) {
  return (
    <div role="radiogroup" className="flex rounded-md bg-raised p-0.5">
      {options.map((o) => (
        <button
          key={o}
          type="button"
          role="radio"
          aria-checked={value === o}
          onClick={() => onChange(o)}
          className={`flex-1 rounded px-3 py-1 text-xs ${value === o ? "bg-surface font-medium shadow-sm" : "text-muted hover:text-fg"}`}
        >
          {label(o)}
        </button>
      ))}
    </div>
  );
}

function Swatches({
  title,
  colors,
  onPick,
}: {
  title?: MessageKey;
  colors: string[];
  onPick: (c: string) => void;
}) {
  if (colors.length === 0) return null;
  return (
    <div className="space-y-1">
      {title && <div className="text-[11px] text-muted">{t(title)}</div>}
      <div className="flex flex-wrap gap-1">
        {colors.map((c) => (
          <button
            key={c}
            type="button"
            title={c}
            aria-label={c}
            onClick={() => onPick(c)}
            className="size-5 rounded border border-line"
            style={{ background: c }}
          />
        ))}
      </div>
    </div>
  );
}

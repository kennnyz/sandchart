import { Eye, EyeOff, Magnet, Ruler } from "lucide-react";
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { drawingKeyAction, MAGNET_CODE, RULER_CODE } from "../chart/drawings/keys";
import { TOOL_GROUPS, TOOLS, toolById, toolsOf, type ToolGroup } from "../chart/drawings/registry";
import { t } from "../i18n";
import { altShortcutLabel } from "../labels";
import type { DrawingStore } from "../state/drawings";
import { Menu } from "./Menu";

/** "KeyT" -> "T". */
const keyName = (code: string) => code.replace(/^Key/, "");

/** Holding a group's button this long opens its list. */
const HOLD_MS = 300;

/**
 * One group of the rail: a button with the group's last-picked tool, and when the group has
 * more tools, a corner that opens their list (as do a hold of the button and a right click).
 */
function ToolSlot({ store, group }: { store: DrawingStore; group: ToolGroup }) {
  const s = store.state;
  const tools = toolsOf(group);
  const id = s.slot(group);
  const button = useRef<HTMLButtonElement>(null);
  const hold = useRef<ReturnType<typeof setTimeout> | null>(null);
  /** The hold opened the list: the click that ends it picks nothing. */
  const held = useRef(false);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const closeMenu = useCallback(() => setMenu(null), []);
  useEffect(() => () => clearTimeout(hold.current ?? undefined), []);
  const tool = id && toolById(id);
  if (!tool) return null;
  const more = tools.length > 1;
  const open = () => {
    const r = button.current?.getBoundingClientRect();
    if (r) setMenu({ x: r.right, y: r.top });
  };
  const stopHold = () => {
    if (hold.current !== null) clearTimeout(hold.current);
    hold.current = null;
  };
  const Icon = tool.icon;
  const name = t(tool.labelKey);
  const groupName = t(`tools.group.${group}`);
  return (
    <div className="tool-slot">
      <button
        ref={button}
        className="tool-button"
        data-testid={`tool-group-${group}`}
        data-tool={tool.id}
        aria-label={name}
        aria-pressed={s.tool === tool.id}
        aria-haspopup={more ? "menu" : undefined}
        aria-expanded={more ? menu !== null : undefined}
        title={t("tools.title", { name, shortcut: altShortcutLabel(keyName(tool.code)) })}
        onPointerDown={(e) => {
          held.current = false;
          if (!more || e.button !== 0) return;
          stopHold();
          hold.current = setTimeout(() => {
            hold.current = null;
            held.current = true;
            open();
          }, HOLD_MS);
        }}
        onPointerUp={stopHold}
        onPointerLeave={stopHold}
        onContextMenu={(e) => {
          e.preventDefault();
          if (more) open();
        }}
        onClick={() => {
          if (held.current) held.current = false;
          else s.toggleTool(tool.id);
        }}
      >
        <Icon size={18} strokeWidth={1.75} />
      </button>
      {more && (
        <button
          className="tool-more"
          data-testid={`tool-more-${group}`}
          aria-label={t("tools.more", { group: groupName })}
          title={t("tools.more", { group: groupName })}
          aria-haspopup="menu"
          aria-expanded={menu !== null}
          onClick={() => (menu ? setMenu(null) : open())}
        />
      )}
      {menu && (
        <Menu
          fixed
          items={tools.map((o) => ({
            id: o.id,
            label: t(o.labelKey),
            icon: o.icon,
            checked: o.id === tool.id,
            shortcut: altShortcutLabel(keyName(o.code)),
            onSelect: () => {
              setMenu(null);
              s.setTool(o.id);
            },
          }))}
          label={groupName}
          testId={`tool-menu-${group}`}
          x={menu.x}
          y={menu.y}
          width={window.innerWidth}
          height={window.innerHeight}
          onClose={closeMenu}
        />
      )}
    </div>
  );
}

/** The tools rail left of the chart, built from the tool registry by group, the magnet switch, hide all, and the drawing shortcuts. */
export function DrawingToolbar({ store }: { store: DrawingStore }) {
  useSyncExternalStore(store.subscribe, store.version);
  const s = store.state;
  const eye = useRef<HTMLButtonElement>(null);
  /** Where the visibility menu opens (window px), or null while it is closed. */
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const closeMenu = useCallback(() => setMenu(null), []);
  const pick = (run: () => void) => () => {
    setMenu(null);
    run();
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const action = drawingKeyAction(e, TOOLS);
      if (!action) return;
      if ("tool" in action) s.toggleTool(action.tool);
      else if ("magnet" in action) s.toggleMagnet();
      else if (!s.command(action.command)) return;
      e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [s]);

  return (
    <nav className="tools" aria-label={t("tools.label")} data-testid="drawing-tools">
      {TOOL_GROUPS.map((group) => (
        <ToolSlot key={group} store={store} group={group} />
      ))}
      <div className="tools-sep" aria-hidden="true" />
      <button
        className="tool-button"
        data-testid="tool-ruler"
        aria-label={t("tools.ruler")}
        title={t("tools.title", { name: t("tools.ruler"), shortcut: altShortcutLabel(keyName(RULER_CODE)) })}
        onClick={() => s.command("ruler")}
      >
        <Ruler size={18} strokeWidth={1.75} />
      </button>
      <button
        className="tool-button"
        data-testid="tool-magnet"
        aria-label={t("tools.magnet")}
        aria-pressed={s.magnet}
        title={t("tools.title", { name: t("tools.magnet"), shortcut: altShortcutLabel(keyName(MAGNET_CODE)) })}
        onClick={() => s.toggleMagnet()}
      >
        <Magnet size={18} strokeWidth={1.75} />
      </button>
      <button
        ref={eye}
        className="tool-button tools-bottom"
        data-testid="tool-hide-all"
        aria-label={t("tools.visibility")}
        aria-pressed={s.hidden}
        aria-haspopup="menu"
        aria-expanded={menu !== null}
        title={t("tools.visibility")}
        onClick={() => {
          const r = eye.current?.getBoundingClientRect();
          setMenu(menu || !r ? null : { x: r.right, y: r.top });
        }}
      >
        {s.hidden ? <EyeOff size={18} strokeWidth={1.75} /> : <Eye size={18} strokeWidth={1.75} />}
        {s.hiddenCount > 0 && (
          <span className="tool-badge mono" data-testid="drawings-hidden-badge" aria-label={t("tools.hiddenBadge", { n: s.hiddenCount })}>
            {s.hiddenCount}
          </span>
        )}
      </button>
      {menu && (
        <Menu
          fixed
          items={[
            {
              id: "toggle",
              label: t(s.hidden ? "tools.showAll" : "tools.hideAll"),
              icon: s.hidden ? Eye : EyeOff,
              onSelect: pick(() => s.toggleHidden()),
            },
            {
              id: "show-hidden",
              label: t("tools.showHidden", { n: s.hiddenCount }),
              icon: Eye,
              disabled: s.hiddenCount === 0,
              onSelect: pick(() => s.showHidden()),
            },
          ]}
          label={t("tools.visibility")}
          testId="visibility-menu"
          x={menu.x}
          y={menu.y}
          width={window.innerWidth}
          height={window.innerHeight}
          onClose={closeMenu}
        />
      )}
    </nav>
  );
}

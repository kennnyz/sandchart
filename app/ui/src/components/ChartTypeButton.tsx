import { ChevronDown } from "lucide-react";
import { useRef, useState } from "react";
import { CHART_TYPES, chartType, type ChartTypeId } from "../chart/types/registry";
import { t } from "../i18n";
import { altShortcutLabel } from "../labels";
import { Menu } from "./Menu";

/** "Digit3" -> "3". */
export const digit = (code: string) => code.replace(/^Digit/, "");

/** The icon of the chart type in force and a menu of the five types; the name is on the chart itself. */
export function ChartTypeButton({ value, onChange }: { value: ChartTypeId; onChange: (id: ChartTypeId) => void }) {
  const ref = useRef<HTMLButtonElement>(null);
  const [at, setAt] = useState<{ x: number; y: number } | null>(null);
  const current = chartType(value);
  const Icon = current.icon;
  const name = t("chartType.current", { type: t(current.labelKey) });
  return (
    <>
      <button
        ref={ref}
        type="button"
        className="tf chart-type-button"
        data-testid="chart-type-button"
        data-type={current.id}
        aria-haspopup="menu"
        aria-expanded={at !== null}
        aria-label={name}
        title={name}
        onClick={() => {
          const r = ref.current?.getBoundingClientRect();
          setAt(at || !r ? null : { x: r.left, y: r.bottom });
        }}
      >
        <Icon size={16} strokeWidth={1.75} />
        <ChevronDown size={12} />
      </button>
      {at && (
        <Menu
          fixed
          items={CHART_TYPES.map((ct) => ({
            id: ct.id,
            label: t(ct.labelKey),
            icon: ct.icon,
            checked: ct.id === current.id,
            shortcut: altShortcutLabel(digit(ct.code)),
            onSelect: () => {
              setAt(null);
              onChange(ct.id);
            },
          }))}
          label={t("chartType.label")}
          testId="chart-type-menu"
          x={at.x}
          y={at.y}
          width={window.innerWidth}
          height={window.innerHeight}
          onClose={() => setAt(null)}
        />
      )}
    </>
  );
}

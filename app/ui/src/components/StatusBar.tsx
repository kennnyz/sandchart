import type { ConnectionState } from "../backend/types";
import { t } from "../i18n";
import type { UpdateStore } from "../state/update";
import { UpdateBanner } from "./UpdateBanner";
import { VersionPopover } from "./VersionPopover";

export interface StatusBarProps {
  source: string;
  connection: ConnectionState;
  /** The open pair's module is off: the connection says nothing about it. */
  moduleOff: boolean;
  updates: UpdateStore;
}

export function StatusBar({ source, connection, moduleOff, updates }: StatusBarProps) {
  return (
    <footer className="statusbar mono" data-testid="status-bar">
      <span data-testid="status-line">{t("status.line", { source, state: t(moduleOff ? "status.moduleOff" : `status.${connection}`) })}</span>
      <span className="spacer" />
      <UpdateBanner store={updates} />
      <span>{t("status.utc")}</span>
      <VersionPopover store={updates} />
    </footer>
  );
}

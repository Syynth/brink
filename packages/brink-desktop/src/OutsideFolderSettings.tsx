/**
 * Settings › Outside folders: the folders outside the open project that its
 * story may include `.ink` files from. The answers are kept on this computer,
 * so a downloaded project can't allow itself.
 */

import { useCallback, useEffect, useState } from "react";
import { SettingsGroup, SettingsRow, SettingsToggle } from "@brink-lang/studio";
import type { OutsideFolder } from "./tauri-provider.js";

export interface OutsideFolderSettingsApi {
  /** The folders that the open project asked for. */
  folders(): Promise<OutsideFolder[]>;
  answer(folder: string, allowed: boolean): Promise<void>;
}

export function OutsideFolderSettings({ api }: { api: OutsideFolderSettingsApi }) {
  const [folders, setFolders] = useState<OutsideFolder[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(async () => {
    try {
      setFolders(await api.folders());
    } catch (e: unknown) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, [api]);
  useEffect(() => void reload(), [reload]);

  const answer = async (folder: string, allowed: boolean): Promise<void> => {
    setError(null);
    try {
      await api.answer(folder, allowed);
    } catch (e: unknown) {
      setError(e instanceof Error ? e.message : String(e));
    }
    await reload();
  };

  return (
    <SettingsGroup title="Outside folders">
      {folders?.length === 0 && (
        <SettingsRow
          title="None"
          description="A folder is listed here once this story includes an .ink file from outside its own folder."
        >
          {null}
        </SettingsRow>
      )}
      {folders?.map(({ folder, allowed }) => (
        <SettingsRow
          key={folder}
          title={folder}
          description="This project can read the .ink files in this folder, but not change them."
        >
          <SettingsToggle
            checked={allowed === true}
            label={`Allow ${folder}`}
            onChange={(next) => void answer(folder, next)}
          />
        </SettingsRow>
      ))}
      {error !== null && (
        <SettingsRow title="Something went wrong" description={error}>
          {null}
        </SettingsRow>
      )}
    </SettingsGroup>
  );
}

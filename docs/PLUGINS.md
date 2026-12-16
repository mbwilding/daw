# Plugin browser

Click **FX** on an empty track to search for its first effect. When a chain exists, **FX** opens the chain and **+ Add** opens the same search. Right-click **FX** to show its chain. Ctrl-click toggles bypass and Alt-click clears the chain.

![FX browser in DAW](images/fx-picker.png)

<details>
<summary>View Plugin status</summary>

![Plugin status in DAW](images/plugin-status.png)

</details>

<details>
<summary>View Plugin scan</summary>

![Plugin scan in DAW](images/plugin-scan.png)

</details>

**Rigs** beside **+ Add** opens your saved chains. A cable’s **+** searches at that insertion point. Move the pointer over a result or use the arrow keys to preview its editor. Built-in effects and instruments include light and dark previews, so you can see them before adding anything or scanning for plugins. **Capture preview** opens an external editor in a separate background process and saves a picture without adding anything to your project. Search results show VST3 first, then CLAP, VST2 and the remaining formats.

Read the operation and destination at the top of the picker before choosing a result. Click a result or press Enter to apply it. Press Escape or click the close button to cancel. Right-click a supported external plugin in the FX picker to capture or regenerate its preview. **Preferences > Plug-ins > Generate missing previews** processes supported external effects and instruments with no saved image. Canceling keeps completed captures.

## Scan for plugins

Open **Plugin paths** from the FX picker, or go to **Preferences > Plug-ins**. Browse or paste full paths separated by semicolons into the VST2/VST3 or CLAP field. Remove drops a folder from the list and leaves its files alone. Standard system folders remain active.

Startup loads the cached catalog and checks for changes in the background. If a new or modified file needs checking, a progress card shows the current filename and file count. Unchanged installations stay quiet, including previously failed files.

Open **Scan** in the FX picker or plugin status dialog, or search Settings for **Plugin scanning**. **Scan for new plugins** checks only files DAW hasn't seen before. **Retry failed** checks files with errors. **Rescan all plugins** checks every file. Manual scans display progress immediately. After 12 seconds without progress, the scanner warns you and keeps waiting.

For shells, the card shows the file, current plugin and count as the format makes them available. **Skip plugin** skips the current entry. **Skip shell** moves to the next file and keeps entries already found. Before a file identifies its first plugin, skipping applies to the whole file. If an identified entry crashes, the scanner retries without it when the format permits.

Use **Retry failed** to check skipped or failed files again. **Cancel scan** discards the partial scan and keeps the previous plugin list. Failed plugins appear with their paths and errors in Preferences. A full rescan requested during startup runs after the background check.

## Automatic plugin crash protection

On 64-bit Windows, the original POD Farm 2 and Elements VST2 files use a separate process with a legacy address layout during scanning, preview and playback. This avoids a crash in Line 6 TWXY 5.34. Only these workers opt out of high-entropy address allocation. The main application and other plugin processes keep their normal settings. Use **Retry failed** once if the plugins failed in a previous version.

**File > Plugin status** groups unavailable plugins by format and ID and lists affected tracks by number and name, including the master, input FX, nested containers and take FX. Inactive takes are labeled and checked against the catalog. Activate a take before managing its FX. Intentionally offline slots are excluded. The report appears after loading a project if there are problems. Hover over an amber warning beside a track name for one second to see unavailable plugins. Click the warning to reopen the report. Select **Manage** to open the affected FX slot or retry a failed load while stopped. Use **Rescan plugins** after installing a missing plugin. If GGD Studio Cabs Zilla 1.5 expects a missing custom impulse, choose **Locate IR** in its FX panel and select the original WAV. Save a project copy to keep the new reference.

DAW automatically isolates plugins that need crash protection. The FX panel shows **Protected** when an instance runs in a separate worker. Zilla 1.5 uses this protection by default. A crash during startup marks that plugin file, ID and version for isolation on the next load. A first unexpected crash in a shared process can still close the app. Existing projects retain saved per-instance protection. Built-ins and JS effects stay in the app.

Audio crosses shared memory. During playback, a late or stopped worker passes audio through dry. Offline renders wait longer for the worker. The DAW retries a stopped worker once from the last saved state when playback and recording stop. If it stops again, check **File > Plugin status**. Over MCP, the per-slot preference is `sandboxed` and `get_state` reports `own_process` and `crashed`.

[All guides](README.md)

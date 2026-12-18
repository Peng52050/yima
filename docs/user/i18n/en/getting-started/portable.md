---
title: Windows portable
order: 3
description: Using the install-free portable build: extract and run, folder layout, automatic portable mode, self-contained data, upgrading and migration, and how it differs from the installer.
---

The Windows portable build keeps the program, data and settings in one folder. Extract it and run — it writes nothing to system directories, needs no administrator rights, and does not modify the registry. It suits users who prefer not to install, want to carry Yima on a USB drive, or lack administrator permissions.

## Get started

1. From [GitHub Releases](https://github.com/Peng52050/yima/releases/latest), download the zip whose name contains `portable` and extract it to a fixed folder (for example `D:\Yima`).
2. Double-click `yima.exe` to open the control center; on first run it registers the input method and starts the background service.
3. Press `Win + Space` to switch to Yima and start typing.

The old empty `portable` marker file is no longer needed: the program enters portable mode automatically when a `user/` folder exists alongside or above it. You can also set the `YIMA_PORTABLE` environment variable to the root folder (the old marker file still works).

> Extract to a folder that is not under real-time antivirus scanning, and add the whole folder to your antivirus whitelist — the input-method DLL is loaded into every application process and some security tools flag it falsely.

## Folder layout

```text
Yima/
├── yima.exe           control center (GUI panel, also accepts --deploy and other flags)
├── VERSION            version number
├── SHA256SUMS         checksums for bundled components
├── bin/               programs and components (YimaServer.exe / YimaConfig.exe / yima_tsf.dll)
├── data/              bundled read-only data (dictionaries, schemes, models, emoji)
├── user/              your settings and data (back up or migrate this folder)
└── logs/              runtime logs (daily, kept for 7 days)
```

Settings and learning data live in `user\`, logs in `logs\` — nothing is written to `%APPDATA%` or `%LOCALAPPDATA%`. The bundled `data\` stays read-only.

## Upgrade and migrate

- **Upgrade**: download the new portable zip, extract and overwrite `bin\` and `data\`, and keep `user\` to retain your settings and habits. Quit Yima fully before upgrading.
- **Move / back up**: copy the whole `user\` folder into the same portable folder on another machine. `user\.env` holds AI service keys — keep it safe when copying.
- **Verify**: `SHA256SUMS` lists checksums for bundled components; verify with the built-in self-check or a system tool.

## Differences from the installer

| Aspect | Portable | Installer |
|---|---|---|
| Setup | Extract and run, no admin rights | Installer, admin rights required |
| Data location | `user\` under the program folder | `%APPDATA%\Yima` and `%LOCALAPPDATA%\Yima` |
| Start at login | Off by default; add a shortcut yourself | Startup entry created at install |
| Registry | No user data written | Registers COM component and TSF text service |
| Move to another PC | Copy the whole folder | Reinstall and import settings |

Features are otherwise identical. External scheme directory mounting and other custom schemes are covered in [Custom schemes](../advanced/custom-schemes.md). For a hidden candidate window or unresponsive typing, see the [FAQ](../help/faq.md).

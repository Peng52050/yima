---
title: Privacy and help
order: 7
description: Yima's help center: quick checks when something goes wrong, privacy and data, FAQs, how to report feedback, and how to uninstall — find the answer by what you're trying to do.
---

Yima doesn't upload what you type. There's no account and no telemetry. This page gathers where to go when something goes wrong; if your answer isn't here, you can [report feedback](feedback.md).

## Quick checks

Start with these common cases — most take one or two steps:

| Symptom | Try this first |
|---|---|
| Yima isn't in the input method list after installing | Log out and back in; on macOS, if it's still missing, add it under System Settings → Keyboard → Input Sources. See [FAQ · Installing and upgrading](faq.md#installing-and-upgrading) |
| No pinyin or candidate window while typing | The background service may not be running; Yima restarts it when it notices. If it still doesn't respond, start Yima Server from the Start menu. See [FAQ · Typing](faq.md#typing) |
| No candidate window in Start menu / taskbar search | That program is probably still using an old DLL; log out and back in. See [FAQ · The candidate window](faq.md#the-candidate-window) |
| Nothing changed after installing a new version | Programs open before the upgrade need reopening. See [FAQ · Installing and upgrading](faq.md#installing-and-upgrading) |
| Candidates cover the editor's own completion | Switch to English mode. See [English mode](../input/english-mode.md) |
| No response in a password field / don't want it learned | Password and private fields never compose, learn or send anything. See [Privacy · Password fields and private input fields](privacy.md#password-fields-and-private-input-fields) |
| Want to turn off update checks | Settings → About → turn off automatic update checks. See [Privacy · Checking for updates](privacy.md#checking-for-updates) |
| Portable build won't open / settings lost after upgrade | See [Windows portable](../getting-started/portable.md) |
| Want to uninstall or clear only some data | See [Uninstalling](uninstall.md) |

For more cases, see the [FAQ](faq.md).

## Privacy and data

An input method handles every character you type, so this part is worth reading closely:

- **[Privacy](privacy.md)**: when it goes online, what it records on your device, the input log and how to turn it off, password and private fields, and Android contacts and verification-code hints.
- **[Data files and logs](../advanced/data-files.md)**: where the data folder is, what each file holds, how to move it to another computer, and log locations.
- **[Checking for updates](privacy.md#checking-for-updates)**: reads a static version list once a day, never downloads or installs automatically, and can be turned off in Settings.

In short: **pinyin conversion, dictionaries, learning and translations all happen on your device. AI services are off by default; when enabled, data goes straight to a provider you choose yourself — never through Yima.**

## Feedback and contributing

- **[Report feedback](feedback.md)**: GitHub Issues and the QQ group, plus what logs and information to include.
- **[Package logs to the desktop](feedback.md)**: Settings → Advanced bundles logs with a copy of your settings (keys removed) into a zip you can attach to a report.
- To help develop or improve the docs, start with [Contributing](../../../../contributing.md).

## Uninstalling

See [Uninstalling](uninstall.md): steps for each platform, deleting everything including learning data, or clearing only the input log, vocabulary book, a single word, or an imported dictionary. All data lives only on your device — once deleted it can't be recovered, and there are no cloud copies.

## Help for other platforms

- **Linux**: installing candidate panels and common troubleshooting, see [Linux](../platforms/linux.md).
- **Android**: how to enable it, keyboard and panels, see [Android](../platforms/android.md); contacts and verification-code hints, see [Privacy · Contacts on Android](privacy.md#contacts-on-android) and [Android · Autofill and verification codes](../platforms/android.md#autofill-and-verification-codes).

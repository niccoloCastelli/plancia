# Bundled assets

Compiled into the binary by `plancia-ui` (`include_bytes!`), so the app looks
the same on every machine and needs no installed fonts. Each component keeps
its licence file next to it.

| Path | Component | Version | Source | Licence |
|---|---|---|---|---|
| `fonts/hanken-grotesk/` | Hanken Grotesk: Regular, Medium, SemiBold | 3.014 | https://github.com/marcologous/hanken-grotesk (`fonts/ttf`) | OFL-1.1, `OFL.txt` |
| `fonts/jetbrains-mono/` | JetBrains Mono: Regular | 2.304 | https://github.com/JetBrains/JetBrainsMono/releases/tag/v2.304 | OFL-1.1, `OFL.txt` |
| `icons/lucide/` | Lucide icons, a subset, stroke 1.5 px | 1.66.0 | https://github.com/lucide-icons/lucide/releases/tag/1.66.0 | ISC, `icons/LICENSE` |
| `icons/plancia/` | Icons drawn for Plancia in the Lucide style: the resource kinds (pod, deployment, replica-set, stateful-set, daemon-set, job, cron-job), oom-killed, drain, window-restore, zoom-reset, and star-filled (Lucide's star with a fill) | - | this repo | project licence |
| `logo/` | The Plancia mark at 16 px for dark and for light grounds, the Linux application icon (the window and the packages use it), the icon for the system tray and the macOS application icon (for `Plancia.app`) | - | this repo | project licence |

The files are the same ones the mdedit project bundles, so the two apps share
a look. To add an icon, copy its SVG into `icons/lucide/` (or draw one into
`icons/plancia/`) and add a variant to
`Icon` in `crates/plancia-ui/src/icon.rs`.

## Icons

Which icon is used where, which ones are still to be added, and the rule for
adding them are in [docs/icons.md](../docs/icons.md).

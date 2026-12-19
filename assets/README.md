# Bundled assets

Compiled into the binary by `plancia-ui` (`include_bytes!`), so the app looks
the same on every machine and needs no installed fonts. Each component keeps
its licence file next to it.

| Path | Component | Version | Source | Licence |
|---|---|---|---|---|
| `fonts/hanken-grotesk/` | Hanken Grotesk: Regular, Medium, SemiBold | 3.014 | https://github.com/marcologous/hanken-grotesk (`fonts/ttf`) | OFL-1.1, `OFL.txt` |
| `fonts/jetbrains-mono/` | JetBrains Mono: Regular | 2.304 | https://github.com/JetBrains/JetBrainsMono/releases/tag/v2.304 | OFL-1.1, `OFL.txt` |
| `icons/lucide/` | Lucide icons, a subset, stroke 1.5 px | 1.66.0 | https://github.com/lucide-icons/lucide/releases/tag/1.66.0 | ISC, `icons/LICENSE` |
| `icons/plancia/` | Star, filled star and the clusters grid, drawn for Plancia in the same style | - | this repo | project licence |

The files are the same ones the mdedit project bundles, so the two apps share
a look. To add an icon, copy its SVG into `icons/lucide/` (or draw one into
`icons/plancia/`) and add a variant to
`Icon` in `crates/plancia-ui/src/icon.rs`.

## Provisional icons

The project's rule is that icons are designed in the design system before
they are used. These were added while the title bar, menus and cluster rail
were built, before that rule, and stand in until the design system delivers
its icon set. Replacing a file here (same name) is all it takes.

| Icon | File | Used for |
|---|---|---|
| `Icon::Star` | `icons/plancia/star.svg` (drawn for this repo) | Favourite star, not set |
| `Icon::StarFilled` | `icons/plancia/star-filled.svg` (drawn for this repo) | Favourite star, set |
| `Icon::Clusters` | `icons/plancia/clusters.svg` (drawn for this repo) | Catalog button at the top of the cluster rail |
| `Icon::Minus` | `icons/lucide/minus.svg` | Minimise button in the title bar |
| `Icon::Maximize` | `icons/lucide/maximize-2.svg` | Maximise button in the title bar |
| `Icon::Restore` | `icons/lucide/minimize-2.svg` | Restore button in the title bar (window maximised) |
| `Icon::Check` | `icons/lucide/check.svg` | Check mark of a menu row that is on |
| `Icon::Settings`, `Icon::Copy` | `icons/lucide/settings.svg`, `icons/lucide/copy.svg` | Not used yet |

Still without an icon, shown as text only: the menu rows, the sidebar
sections (Cluster, Nodes, Workloads, Config, Network, Storage, Namespaces,
Events, Helm, Argo CD, Access Control, Custom Resources, Automations) and
the kinds inside them.

# Design review 1: foundation

The specification for the foundation areas of design review 1, as it was
handed to the code side: theme, focus and keyboard, shell, left menu, buttons
and inputs, icons and logo. The resource UI areas (table, view header, tree,
status, gauges, side panel, context menu, dialogs, toasts, code view,
namespace picker) have their own specification and are not covered here.
Linux only for now; macOS differences are noted for later.

What the code does differently from this text, and why, is listed at the end
under "Where the code differs".

## 1. Theme tokens

Colours are solid; no token is used with an alpha. The table holds the
values after the second design pass, which corrected contrast: in the dark
theme border-strong and danger-border, and in the light theme bg (no longer
white, so surface and surface-raised stand apart from it), bg-subtle, the
hover and selection tokens, border, border-strong, accent-text, focus-ring,
accent-soft, danger-border, danger-line and the -soft tokens. A third pass
moved the danger family (danger, danger-fill, danger-fill-hover,
danger-text, danger-border, danger-line, danger-soft) to a redder hue,
because the Delete button read as pink.

| Token | Dark | Light | Use |
|---|---|---|---|
| bg | #0D1218 | #F6F8FA | app background behind tables and content |
| bg-subtle | #19212D | #E3E8EE | chrome: cluster bar, left menu, title bar, table header |
| surface | #212D3C | #FFFFFF | cards, the side panel, fields at rest inside panels, secondary buttons |
| surface-raised | #2A3849 | #FFFFFF | floating things: menus, pop-ups, tooltips, dialogs, toasts |
| row-hover | #212E3E | #CFD8E2 | hover fill of a row on bg (tables, trees, code lines) |
| chrome-hover | #2A384A | #BEC9D6 | hover fill of an item on bg-subtle (left menu, cluster bar, tabs) |
| surface-hover | #324255 | #CFD8E2 | hover fill on surface (secondary and ghost buttons, panel rows) |
| menu-hover | #3B4C62 | #CFD8E2 | hover fill of an item on surface-raised (menus, pop-up lists) |
| selected | #334357 | #AEB9C9 | neutral selection: current item in the left menu, cluster bar and segmented control, with medium weight text |
| selected-inactive | #353D46 | #BDC1C6 | selected table rows while keyboard focus is somewhere else |
| border | #313F50 | #D6DCE3 | hairlines: row dividers, card and panel edges, 1px |
| border-strong | #71839C | #738499 | resting border of every control you can type in or toggle (fields, drop-downs, checkboxes, secondary buttons); scrollbar thumb; key caps |
| text | #E6EBF2 | #151B24 | primary text; the only text colour allowed on selected rows |
| text-secondary | #B4BECC | #3D4756 | secondary text, inactive items, key labels, captions |
| text-muted | #8B99AD | #5C6879 | table headers, placeholders, counts, Inactive and Unknown status marks; only on bg, bg-subtle and surface |
| accent | #E86A43 | #D9542B | ember: the line that marks the active cluster and active tab, the resize handle while dragging, the logo needle; graphics only, never text |
| accent-text | #FF8A5C | #A03814 | ember text and links |
| accent-soft | #623322 | #F6C2AE | selected table and tree rows while the table has keyboard focus |
| accent-strong | #FF7A45 | #C2471F | primary button fill, one per view |
| accent-strong-hover | #FF9466 | #A83C18 | primary button fill on hover and press |
| on-accent | #0D1218 | #FFFFFF | label on accent-strong fills, semibold |
| focus-ring | #FF8A5C | #A03814 | keyboard focus outline, 2px wide and 1px outside the control; same value as accent-text |
| selection | #2C4A73 | #C9DCF5 | text selection highlight (cool blue so it stays visible on selected rows) |
| danger | #F36679 | #A41226 | error status mark, error icons, gauge over its limit, OOM honeycomb cell outline |
| danger-fill | #B21D31 | #A41226 | fill of the Delete button on hover and of the confirm button in a destructive dialog; OOM cell fill |
| danger-fill-hover | #CB2138 | #8B0F20 | hover and press of a filled destructive button |
| on-danger | #FFFFFF | #FFFFFF | label on danger-fill, semibold |
| danger-text | #FF8A9A | #A41226 | label of the quiet Delete button and of destructive menu items; error text under a field |
| danger-border | #CB6270 | #C3626F | border of the quiet Delete button and of a field with an error |
| danger-line | #753844 | #D1909B | border of an error banner |
| danger-soft | #321F28 | #ECDCE1 | solid ground of error banners, the quiet Delete button and OOM badges |
| success | #6FBF86 | #2F7042 | Ok status mark (Running, Ready, Healthy, Synced); gauge fill under the request line |
| success-soft | #1D2E2A | #DEE8E4 | solid ground of success banners and toasts; healthy honeycomb cells |
| info | #7FB2E5 | #2A66A3 | Progress status mark (Pending, Connecting, Progressing); loading line |
| info-soft | #1F2C39 | #DEE6F0 | solid ground of info banners; pending honeycomb cells |
| warning | #D6A24A | #7D5200 | warning status mark and warning text; gauge fill between request and limit |
| warning-soft | #2D2920 | #E7E4DC | solid ground of warning banners; warning honeycomb cells |
| neutral-soft | #212830 | #E4E7EB | solid ground of neutral chips and count badges; inactive honeycomb cells |
| syntax-key | #96B6D7 | #2B5F94 | YAML keys and JSON property names in the code view |

Renames and removals:

- warning-text becomes warning; warning-bg becomes warning-soft.
- danger-hover is removed. Quiet Delete hover and the confirm button use
  danger-fill; its own hover is danger-fill-hover; the label on it is
  on-danger (not on-accent).
- Hover is no longer surface-raised. Use the hover token of the ground the
  item sits on: row-hover on bg, chrome-hover on bg-subtle, surface-hover on
  surface, menu-hover on surface-raised.
- Menu, cluster bar and segmented-control selection use selected (neutral)
  with medium weight, not accent-soft.
- Banners and badges use the solid -soft tokens instead of a status colour
  at 10 to 22 percent opacity.
- Shadow: dark offset 0 6px, blur 20px, black at 0.5 alpha; light offset
  0 6px, blur 20px, colour 21,27,36 at 0.14 alpha.

Other tokens: radius-md is 6 (was 8); radius-lg is removed (cards use
radius-md); radius-sm stays 4. mono is 12px (was 12.5). eyebrow is removed:
use the new label style (12px semibold, sentence case, text-secondary) for
captions and section titles, and table-header (11px semibold uppercase,
text-muted) for table column headers only. Numbers in tables and gauges use
tabular figures (the font's tnum feature if iced can set it, otherwise the
mono face for number columns) and align right. New layout sizes: focus ring
2px with 1px offset, cluster bar width 48, sidebar width 208, min 176, max
360, collapsed 44, control height 28, menu item height 28.

Contrast pairs for the crate test: text and text-secondary on every ground,
hover and selection token and every -soft token at 4.5; text-muted on bg,
bg-subtle, surface at 4.5; accent-text, syntax-key, danger-text on their
grounds at 4.5; on-accent on accent-strong and its hover at 4.5; on-danger on
danger-fill and its hover at 4.5; border-strong, danger-border and focus-ring
on their grounds at 3.

Rules added by the second design pass:

- text-muted is used only on bg, bg-subtle and surface at rest, never on a
  hover, selected or raised ground. So menu shortcuts use text-secondary;
  counts in the left menu use text-secondary and the count on the current
  item uses text; a search placeholder inside a pop-up uses text-secondary.
- A destructive menu item hovers on danger-soft, not menu-hover.
- border-strong and danger-border reach 3:1 on surface-raised as well as on
  their other grounds.
- Shortcuts on macOS (for later): Ctrl becomes Cmd, except Ctrl+Tab, which
  stays Ctrl+Tab.
- In the resource UI, tables have no type-ahead; the single letters L, S and
  E are shortcuts and the slash key filters. Region focus and the shortcut
  registry must not swallow those keys while a table, tree or side panel has
  focus.

Migration: the renamed or removed names (warning-text, warning-bg,
danger-hover, radius-lg, eyebrow) stay as marked deprecated aliases that map
to the nearest new token until nothing refers to them.

## 2. Focus and keyboard

- Focus ring: whatever has keyboard focus shows a 2px outline in focus-ring,
  1px outside its edge, following its corner radius. Inside a table or tree
  the ring is drawn inside the row. It appears for keyboard focus only, not
  after a mouse click, except in text fields where it always shows. It never
  relies on a colour change of the border alone.
- Tab order: Tab moves between the regions of the window in reading order:
  cluster bar, left menu, view header, table, side panel. Inside a region the
  arrow keys move and Tab leaves. F6 jumps between regions. When a pop-up,
  menu or dialog opens, focus moves into it and returns to where it was when
  it closes.
- Shortcuts: Ctrl+1 to Ctrl+9 open the first nine clusters; Ctrl+Tab goes to
  the next cluster; Ctrl+B collapses or expands the left menu; Ctrl+Shift+N
  opens the namespace checklist; Ctrl+, opens Settings; Ctrl+Q quits; Ctrl+K
  command palette (the shortcut is reserved, the palette comes later); Ctrl+/
  shows Help, Keyboard shortcuts (a list of all shortcuts); Ctrl+F and /
  focus the filter field. Single letters act only while a table, tree or the
  side panel has focus, never while typing in a field.
- Shortcuts are shown at the right of every menu item that has one and in
  the tooltip of every button that has one. One shortcut registry in the app
  feeds menus, tooltips and the shortcuts list.
- The table, tree and side panel regions belong to the resource UI: the
  foundation provides the region-focus mechanism and the focus ring style in
  plancia-ui.

## 3. Shell

**Cluster bar.** 48px wide on bg-subtle with a border line on its right. A
tile is 32px square with radius-md corners, a surface fill and a
border-strong line, showing the cluster's two-letter short name in semibold
ui-small text-secondary. Tiles are 6px apart. Favourite clusters come first,
then a 24px divider, then the rest in kubeconfig order. Open cluster: the
tile takes the neutral selected fill and text colour, and a 2px accent line
runs along the left edge of the bar beside it; the tile itself is not ember.
Hover on other tiles is chrome-hover. Connection state: a status mark on the
tile's bottom-right corner with a 2px ring in the bar's colour: Ok when
connected, Progress while connecting, Error when unreachable, Inactive when
not connected. Tooltip: to the right of the tile, at once on hover or focus,
with the full cluster name, the state as mark and word, and the shortcut.
Right-click menu: Connect or Disconnect, Add to favourites, Rename, Settings,
Remove. Under the tiles an Add cluster button, and Settings at the bottom. Up
and Down move between tiles. Drag to reorder is optional. This replaces the
stable-colour avatars: tiles are neutral now.

**Menus.** Surface is surface-raised with a 1px border, radius-md corners,
the popover shadow and 4px padding, 200 to 280px wide. Items are 28px rows
with radius-sm corners: a 16px icon in text-secondary, the label in text, and
the shortcut right-aligned in mono text-secondary. Every item has an icon. The
item under the pointer or the arrow keys fills with menu-hover. Groups are
separated by a 1px border line with 4px above and below. A label ends in an
ellipsis when the command asks for more before acting. Disabled items are 45
percent opacity. A destructive item is last in its menu, after a separator,
in danger-text with the trash-2 icon. Keyboard: Up and Down move, Right opens
a submenu, Enter runs the item, Escape closes and returns focus; typing a
letter jumps to the next item that starts with it. The open menu's title in
the bar takes the neutral selected fill. Menu bar on Linux: File, View,
Cluster, Help (the Cluster menu has the cluster commands: connect or
disconnect, reload, close, add to favourites).

**Title bar on Linux.** Drawn by Plancia, 34px on bg-subtle: the mark, the
menus, the title, the sidebar toggle (panel-left icon), then minimise,
maximise, close on the right. Dragging moves the window; double-click
maximises. Window title: cluster, a middle dot, then the view, for example
"dev · Pods".

**Theme.** Follows the system's light or dark setting by default and changes
live when it changes; Settings can pin Dark or Light (three options: System,
Dark, Light).

**Scrollbars.** 8px, no track, a fully rounded border-strong thumb that
becomes text-muted under the pointer. The thumb shows only while the pointer
is over the scrolling area or while it is dragged, never when the content
fits, and is at least 24px long. Pointer: text cursor over selectable text,
resize cursor over resize handles, normal arrow over buttons and rows. Menus
and tooltips appear without animation.

**Tooltip.** A small surface-raised box with a 1px border, radius-md corners
and the popover shadow, padding 4px by space-2, ui-small text in text colour.
It appears 500ms after the pointer rests on the target, or at once when the
target gets keyboard focus, and goes away when the pointer leaves or on
Escape. It sits 6px below the target, or above when there is no room (the
cluster bar's sits to the right and appears at once). Uses: the name of an
icon-only button followed by its shortcut in key caps; the full text of a
clipped value; the name and state of a cluster. Never holds buttons or links.

## 4. Left menu

- 208px wide on bg-subtle. Items are text-secondary; hover is chrome-hover
  with text colour. The current item takes the neutral selected fill with
  text in medium weight (not ember). A closed group holding the current item
  takes the selected fill. Rows have radius-md corners and a 2px gap. Group
  names are sentence case.
- Chevron: chevron-right when closed, chevron-down when open, as two icons.
  The rotating one is acceptable if swapping is awkward.
- Counts: shown only for groups that are open, at the right in ui-small
  text-secondary (text on the current item) with tabular figures. A count of 0 is shown as 0. The numbers
  come from the app.
- Resize and collapse: the right edge is a resize handle (8px hit area, 2px
  border-strong line on hover, accent while dragging). Width between 176 and
  360; double-click returns it to 208. Dragging below the minimum, or Ctrl+B,
  or the panel-left button in the title bar, collapses it to 44px: icons
  only, one per top-level entry and group, each with a tooltip. Pressing a
  group icon while collapsed opens its sub-resources as a menu beside it.
  Width and collapsed state are remembered in the settings file.
- Namespace footer: the caption uses the label style. The field's wording
  and its tooltip belong to the picker. The footer keeps working at every
  width, and when collapsed the slot gives the app a compact mode, so the
  mounted content can show a 32px icon button with a count badge.
- Keyboard: Up and Down move through visible rows, Right opens a group, Left
  closes it or moves to its group, Enter opens the view.

## 5. Buttons and inputs

- **Button.** Four kinds, all 28px tall with space-3 horizontal padding,
  radius-md corners. Primary: accent-strong fill, semibold on-accent label,
  accent-strong-hover on hover and press; one per view. Secondary: surface
  fill with a border-strong line, surface-hover on hover. Ghost: no fill or
  line until hovered. Danger: danger-soft fill, danger-border line,
  danger-text label, always with the trash-2 icon before its label; on hover
  and press it fills with danger-fill and the label becomes on-danger.
  Disabled buttons are 45 percent opacity and cannot take focus. Icons are
  16px and sit space-2 before the label; an icon-only button is 28px square
  and needs a tooltip.
- **Text field.** 28px tall, space-2 padding, radius-md, bg fill, 1px
  border-strong line at rest; hover changes the line to text-muted; focus is
  the ring, the border does not change colour. Label above in the label
  style, 4px away; help text below in ui-small text-muted; an invalid field
  gets a danger-border line and its help text becomes the error in
  danger-text. Disabled 45 percent opacity. Placeholder is text-muted.
- **Checkbox.** 16px box, radius-sm, bg fill, 1px border-strong line.
  Checked: fill text-secondary with a check in bg colour (neutral, not
  ember). A dash marks a mixed state. Pressing the label toggles; Space
  toggles when focused.
- **Drop-down.** Closed it looks like a field on surface: 28px, 1px
  border-strong, radius-md, with a chevron-down icon in text-secondary at the
  right that does not rotate. Open: a menu 4px under it at the same width,
  styled like menus; options are 28px rows with menu-hover; the current
  option is medium weight with a check icon at the right and no coloured
  fill.
- **Segmented control.** A bg-subtle track with a 1px border and radius-md
  corners, 2px padding, 22px segments with radius-sm corners. Current
  segment: selected fill, text colour, medium weight; others text-secondary
  with chrome-hover on hover. Left and Right move between segments.
- **Filter field.** A text field with a 16px search icon in text-muted before
  the text; while empty and not focused it shows its shortcut, the slash key,
  as a key cap at the right; with a value the key cap is replaced by a 20px
  clear button. The key cap is a small reusable piece (border-strong line,
  mono text).

Every changed or new widget is shown in the gallery in both themes, with
headless tests for: focus ring on keyboard focus only, menu keyboard
navigation, sidebar resize limits and collapse, tooltip delay, cluster bar
selection and shortcuts.

## 6. Icons

Twelve more Lucide 1.66.0 icons: minus, layout-grid, import, log-out,
shield-check, list-ordered, cog, timer, webhook, signpost, component, box.

Two more of Plancia's own:

- `window-restore.svg`: a rect with x 4, y 8, width 12, height 12, rx 2;
  then a path with d `M8 8V6a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-2`.
  Two overlapping rounded squares.
- `star-filled.svg`: the Lucide star icon's single path with
  `fill="currentColor"` added.

Mapping: minimise minus; maximise square; restore window-restore; favourite
on star-filled, favourite off star; catalog or home layout-grid; Import
kubeconfig import; Quit log-out; Clusters (View menu) boxes; About info;
PodDisruptionBudget shield-check; PriorityClass list-ordered; RuntimeClass
cog; Lease timer; MutatingWebhookConfiguration and
ValidatingWebhookConfiguration webhook; IngressClass signpost; a custom
resource kind component; any other built-in kind box. Confirmed earlier
picks: unplug Close cluster, plug-zap Open cluster, refresh-cw Reload
kubeconfig, route EndpointSlice. The icon keeping its resting colour on
hover and the empty icon slot are accepted.

## 7. Logo

Files under `assets/logo/`:

- `plancia-mark-16.svg` (for dark grounds; use below 24px, in the title bar
  and as the window icon): 16 by 16, viewBox `0 0 16 16`. A polygon with
  points `8,1.3 13.8,4.65 13.8,11.35 8,14.7 2.2,11.35 2.2,4.65`, fill none,
  stroke #E6EBF2, stroke-width 1.7, stroke-linejoin round. Then a polygon
  with points `11.2,4.8 9.5,9.5 4.8,11.2 6.5,6.5`, fill #E86A43.
- `plancia-mark-16-on-light.svg`: the same two polygons, with stroke #151B24
  on the first and fill #D9542B on the second.
- `plancia-app-icon-linux.svg`: 256 by 256, viewBox `0 0 48 48`. Four
  polygons in order: (1) points `24,3 42.2,13.5 42.2,34.5 24,45 5.8,34.5
  5.8,13.5`, fill #E86A43, stroke #E86A43, stroke-width 3, stroke-linejoin
  round; (2) points `24,8.5 37.4,16.25 37.4,31.75 24,39.5 10.6,31.75
  10.6,16.25`, fill none, stroke #0D1218, stroke-width 2.6, stroke-linejoin
  round; (3) points `33,15 27.5,27.5 20.5,20.5`, fill #0D1218; (4) points
  `15,33 20.5,20.5 27.5,27.5`, fill #FFE9DF.
- The macOS app icon is pending (Linux first).

The 16px mark goes in the title bar (the on-light variant in the light
theme) and is the window icon; the window icon needs a raster, rendered from
the Linux app icon SVG. PNG and ICO exports do not exist yet.

## Where the code differs

What the code does differently from the text above, and why. Most of it is
what iced 0.14 cannot do.

**Theme**

- Contrast: with the corrected values all 63 pairs of the crate test pass in
  both themes.
- Tabular figures: iced 0.14 has no way to set a font feature, so `tnum`
  cannot be switched on. Number columns can use the mono face instead.

**Focus and keyboard**

- iced has no focus for buttons, rows or tiles, only for text fields. So
  keyboard focus is application state (`plancia_ui::focus::Focus`): regions
  in reading order, a current one, and whether focus came by keyboard. The
  ring is drawn by `focus::ring` around the current item of the current
  region.
- A text field's ring is its own outline (2 px in focus-ring), not a ring
  1 px outside it: a text field cannot report its focus to a wrapper, and
  iced draws nothing outside a field.
- Tab moves between regions, including out of a text field: iced's text
  field does not use Tab.
- When a menu or dialog closes, focus returns to the region it was in. Tab
  does not walk the controls inside a dialog; instead Left and Right move
  between the buttons of its bottom row, Enter runs the focused one and
  Escape cancels. Focus starts on Cancel or Close, so Enter never runs a
  destructive action unless the user moved to it.
- Single letters are never taken by the shell. The shortcuts with Ctrl are;
  Ctrl+Shift+N, Ctrl+K and Ctrl+F are reserved: listed, kept free, and left
  to their owners.

**Shell**

- Cluster bar: every cluster of the catalog has a tile, favourites first,
  then the divider, then the rest, each group in kubeconfig order until it
  is arranged. The tiles scroll when they do not fit; the catalog button
  stays at the top and Add and Settings at the bottom.
- Cluster bar menu: Connect or Disconnect, the favourite toggle, Move up,
  Move down, Rename, Settings and, after a separator, Remove. The menu key
  opens it for the tile the keyboard is on. Drag to reorder is not built:
  Move up and Move down arrange a tile within its group instead, and the
  order is kept in the settings.
- Rename gives a cluster a display name and a short name of up to two
  letters for its tile; Settings adds the favourite flag and shows the
  context, the server and the kubeconfig file. Remove takes a kubeconfig
  file that was added in Plancia out of the settings, with every cluster
  it defines, or hides a cluster of a file Plancia always reads; Settings
  lists the hidden ones with a Show button. Names, order and the hidden
  list live in the settings file: no kubeconfig file is edited or deleted.
  The Clusters page still lists clusters by their context name.
- Left menu: a label that does not fit ends with an ellipsis and has the
  whole name in a tooltip. Collapsed, a group's icon opens its kinds as a
  menu beside it.
- Left menu, Custom Resources: every API group, and the other built-in
  kinds, is a group inside the section with a chevron, its name, the number
  of kinds it holds and its kinds one level in. They start closed, open and
  close one by one, and going to a kind opens its group. Which are open is
  kept in the settings as `custom-resources/<API group>`, the same for
  every cluster. Collapsed, the section's menu heads each API group's kinds
  with its name.
- Left menu edge: the resize handle is the last 4 px of the menu, 2 px are
  free, then come the 8 px of the scrollbar, and the rows end where the
  scrollbar starts (14 px before the edge; 8 px at the left). Collapsed,
  the icons stay centred with 8 px on each side, the handle keeps its 4 px
  and the scrollbar is the 4 px beside it.
- Theme button: it shows the theme a press switches to (System, then
  Light, then Dark, then System again), not the current one.
- Tooltips: iced's tooltip follows the pointer only. It cannot appear when
  its target gets keyboard focus, Escape does not dismiss it, and it is kept
  inside the window but does not flip above its target when there is no
  room below.
- Menus: no menu of the app has a submenu, and the menu widget has none, so
  Right does not open one; in the menu bar Left and Right move between the
  menus.
- Title bar: 34 px with the mark, the menus, the title, the sidebar toggle
  and the theme button, then the window buttons.
- Scrollbars: `plancia_ui::scroll` holds the rules. A scrollable takes its
  direction (`scroll::vertical()`, `horizontal()`, `both()`: 8 px) and its
  style (`scroll::style`) from there; in iced the width belongs to the
  direction, not to the style. The thumb shows while the pointer is over
  the scrolling area, which covers scrolling with the wheel; iced does not
  tell a style that a scrollable is being scrolled, so a list scrolled from
  the keyboard with the pointer elsewhere shows no thumb. iced's scrollable
  has no minimum thumb length (its own floor is 2 px); `scroll::MIN_THUMB`
  and `scroll::thumb` give the 24 px minimum to widgets that draw their own
  scrollbar.
- Pointer shapes: iced shows the text cursor over fields and the resize
  cursors over the handles; other text is not selectable, so it has no text
  cursor.
- Theme: the system's light or dark setting is read through the XDG desktop
  portal (iced uses the `mundy` crate) and followed live. When the desktop
  reports no preference, or there is no portal, Plancia uses the dark theme.

**Left menu**

- Chevron: one chevron-right icon, turned a quarter when the group is open,
  rather than two icons.
- Collapsed: the namespace footer is left out while collapsed, until the
  picker has a compact form. The slot is ready: `App::sidebar_footer` gets
  `collapsed: bool` and returns what to mount.
- Counts: the numbers come from the app per kind; a group shows them only
  while it is open, because its items are only shown then.

**Buttons and inputs**

- An icon keeps its resting colour when its button or row is hovered,
  except on the quiet Delete, whose icon turns with its label.
- Disabled buttons cannot be pressed; they cannot take focus because
  buttons have no focus at all.
- Checkbox, drop-down, segmented control and filter field are widgets of
  the resource UI. The foundation provides their styles (`style::field`,
  `style::segment`, `style::segment_track`, `style::select`) and the key
  cap (`tip::key_cap`).

**Logo**

- The window icon is the Linux app icon rasterised at start with resvg, at
  128 px. PNG and ICO exports and the macOS app icon are pending.

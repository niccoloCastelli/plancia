//! The screens: tab strip, cluster catalog, and the pages of a cluster tab.
//! Everything is assembled from `plancia-ui` widgets; the only work done
//! here is mapping `plancia-core` data onto them.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, scrollable, stack, text};
use iced::{Alignment, Element, Length, Padding};
use plancia_core::{CellValue, ClusterEntry, ConnectionState, NamespacePhase, display_path, sort};
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::table::Align;
use plancia_ui::typography::*;
use plancia_ui::widget::{self, Field};
use plancia_ui::{ColorToken as T, Icon, Status, Theme, chrome, font};

use crate::app::{Active, App, ClusterTab, Message, Namespaces};
use crate::section::Section;
use crate::shell::{Msg, Zoom, star_id};

/// The connection state in the shared status vocabulary.
pub fn connection_status(state: &ConnectionState) -> (Status, &'static str) {
    match state {
        ConnectionState::Disconnected => (Status::Inactive, "Disconnected"),
        ConnectionState::Connecting => (Status::Progress, "Connecting"),
        ConnectionState::Connected { .. } => (Status::Ok, "Connected"),
        ConnectionState::Failed { .. } => (Status::Error, "Failed"),
    }
}

fn namespace_status(phase: NamespacePhase) -> Status {
    match phase {
        NamespacePhase::Active => Status::Ok,
        NamespacePhase::Terminating => Status::Progress,
        NamespacePhase::Unknown => Status::Unknown,
    }
}

/// One line of text that is cut off rather than wrapped.
fn cell<'a>(content: impl Into<Element<'a, Message>>, width: Length) -> Element<'a, Message> {
    container(content).width(width).clip(true).into()
}

fn line<'a>(t: &'a Theme, value: impl Into<String>, token: T) -> iced::widget::Text<'a> {
    text(value.into()).size(UI).color(t.color(token)).wrapping(Wrapping::None)
}

/// The path of a kubeconfig file in the room its column has: cut at the
/// start when it does not fit, so the file's name stays, with the whole
/// path in a tooltip.
fn kubeconfig_path<'a>(t: &'a Theme, path: String) -> Element<'a, Message> {
    let shown = iced::widget::responsive(move |size| {
        let advance = UI * plancia_ui::table::UI_TEXT_ADVANCE;
        let (shown, cut) = plancia_ui::table::fit_end(path.as_str().into(), size.width, advance);
        // On a row that can be hovered: secondary, not muted.
        let text: Element<'a, Message> = line(t, shown.into_owned(), T::TextSecondary).into();
        if cut { plancia_ui::tip::tip(t, text, path.clone()) } else { text }
    });
    container(shown).height(UI * 1.4).into()
}

/// The columns of the Clusters page.
pub(crate) fn catalog_columns() -> Vec<plancia_ui::table::Column> {
    use plancia_ui::table::{Column, ColumnWidth};
    vec![
        Column::new("Context", ColumnWidth::Fill(3)).at_least(120.0),
        Column::new("Cluster", ColumnWidth::Fill(2)).at_least(80.0),
        Column::new("Server", ColumnWidth::Fill(4)).at_least(120.0),
        Column::new("Namespace", ColumnWidth::Fill(2)).at_least(80.0),
        Column::new("Kubeconfig", ColumnWidth::Fill(3)).at_least(100.0),
        Column::new("Status", ColumnWidth::Fixed(132.0)),
    ]
}

impl App {
    /// The name field of the question on screen, when the cluster is
    /// protected and the question is about something destructive: what
    /// every dialog of a cluster passes to the confirmation.
    pub(crate) fn typed_name<'a>(&'a self, tab: &'a ClusterTab) -> Option<plancia_ui::confirm::Typed<'a, Message>> {
        let id = tab.id;
        Some(plancia_ui::confirm::Typed {
            name: tab.name_wanted()?,
            typed: &tab.typed,
            on_input: Box::new(move |typed| Message::TypeName(id, typed)),
        })
    }

    /// Why the controls beside it are disabled, on a read-only cluster.
    pub(crate) fn read_only_note(&self) -> Element<'_, Message> {
        let t = self.theme();
        row![widget::icon(t, Icon::Lock, ICON_SM, T::TextSecondary), widget::muted(t, crate::protect::READ_ONLY)]
            .spacing(SPACE_2)
            .align_y(Alignment::Center)
            .into()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let _timer = crate::devtools::view_timer();
        let t = self.theme();
        let body = match (self.active, self.active_tab()) {
            (Active::Fleet, _) => self.fleet_view(),
            (_, Some(tab)) => self.cluster_view(tab),
            (_, None) => self.catalog_view(),
        };
        let page = column![self.title_bar(), row![self.rail(), widget::divider_v(t), body].height(Length::Fill)];
        let base = container(page).width(Length::Fill).height(Length::Fill).style(style::app_bg(t));
        let overlays = self.overlays();
        let window: Element<'_, Message> = if overlays.is_empty() {
            base.into()
        } else {
            stack(std::iter::once(base.into()).chain(overlays)).width(Length::Fill).height(Length::Fill).into()
        };
        // Ctrl and the wheel zoom, wherever the pointer is.
        plancia_ui::zoom::wheel(window, |larger| Message::Shell(Msg::Zoom(if larger { Zoom::In } else { Zoom::Out })))
    }

    fn catalog_view(&self) -> Element<'_, Message> {
        let t = self.theme();
        let files: Vec<String> = self.catalog.files().iter().map(|p| display_path(p)).collect();
        let subtitle = if !self.catalog_loaded {
            "Reading kubeconfig...".to_string()
        } else if files.is_empty() {
            "No kubeconfig file found".to_string()
        } else {
            format!("{} from {}", plural(self.catalog.entries().len(), "context"), files.join(", "))
        };
        let header = row![
            column![widget::title(t, "Clusters"), widget::muted(t, subtitle)].spacing(SPACE_1).width(Length::Fill),
            widget::text_button(t, "Import kubeconfig...", Btn::Secondary, Some(Message::ImportKubeconfig)),
            widget::text_button(t, "Reload kubeconfig", Btn::Secondary, Some(Message::ReloadCatalog)),
        ]
        .spacing(SPACE_2)
        .align_y(Alignment::Center);

        let mut page = column![header].spacing(SPACE_4).padding(SPACE_5);
        page = page.push(self.notice());
        for warning in self.catalog.warnings() {
            let message = format!("{} was skipped: {}", display_path(&warning.path), warning.message);
            page = page.push(widget::banner(t, Banner::Warning, message, None));
        }

        if !self.catalog_loaded {
            return page.into();
        }
        if self.catalog.is_empty() {
            let searched: Vec<String> = self.catalog.searched().iter().map(|p| display_path(p)).collect();
            let detail = format!(
                "Plancia lists the contexts of your kubeconfig. It looked in: {}. \
                 Import a kubeconfig file from the File menu, or set KUBECONFIG and reload.",
                searched.join(", ")
            );
            return page.push(widget::placeholder(t, "No clusters yet", detail)).into();
        }

        // Favourites first, in their own group; the rest below.
        let (favourites, others): (Vec<&ClusterEntry>, Vec<&ClusterEntry>) =
            self.catalog.entries().iter().partition(|e| self.settings.is_favourite(&e.source, &e.context));
        // Each group in the order the cluster bar was arranged in.
        fn key<'e>(entry: &'e &ClusterEntry) -> (&'e std::path::Path, &'e str) {
            (entry.source.as_path(), entry.context.as_str())
        }
        let (mut favourites, mut others) =
            (self.settings.arranged(favourites, key), self.settings.arranged(others, key));
        // Sorted by a column, each group among itself.
        for group in [&mut favourites, &mut others] {
            crate::sorting::rows(
                group,
                self.catalog_sort,
                |entry, column| self.catalog_sort_key(entry, column),
                |entry| entry.context.clone(),
            );
        }
        let grid = self.grids.get(crate::grid::GridId::Clusters);
        let table = iced::widget::responsive(move |size| {
            use plancia_ui::table::Edge;
            // What the star's slot and the row's padding leave.
            let inner = size.width - 2.0 * SPACE_3 - ICON_BUTTON - SPACE_3;
            let columns = grid.columns();
            let widths = crate::grid::bounded(columns, inner, SPACE_3);
            let room = |column| crate::grid::room(columns, column, inner, SPACE_3);
            let mut head = row![Space::new().width(ICON_BUTTON)]
                .spacing(SPACE_3)
                .padding(Padding::from([0.0, SPACE_3]))
                .height(TABLE_HEADER_HEIGHT)
                .align_y(Alignment::Center);
            // The titles sort as those of every table do: the same
            // button, the same arrow; and their edges resize the same.
            for (index, (column, width)) in columns.iter().zip(&widths).enumerate() {
                let sorted = self.catalog_sort.filter(|sort| sort.column == index).map(|sort| sort.descending);
                let title = plancia_ui::table::header_title(
                    t,
                    &column.title,
                    Align::Left,
                    sorted,
                    false,
                    Some(Message::SortCatalog(index)),
                );
                head = head.push(grid.header(t, title, index, *width, Edge::Right, room(index)));
            }
            let head = container(head).width(Length::Fill).style(style::table_head(t));
            let mut table = column![head, widget::divider_h(t)];
            let grouped = !favourites.is_empty();
            if grouped {
                table =
                    table.push(container(widget::label(t, "Favourites")).padding(Padding::from([SPACE_2, SPACE_3])));
            }
            for entry in &favourites {
                table = table.push(self.catalog_row(entry, true, &widths));
            }
            if grouped && !others.is_empty() {
                table = table
                    .push(container(widget::label(t, "Other clusters")).padding(Padding::from([SPACE_2, SPACE_3])));
            }
            for entry in &others {
                table = table.push(self.catalog_row(entry, false, &widths));
            }
            let table = scrollable(table)
                .direction(plancia_ui::scroll::vertical())
                .height(Length::Fill)
                .style(style::scroll(t));
            grid.tracked(table, |column| (Edge::Right, room(column)))
        });
        page.push(table).into()
    }

    /// What a cluster is worth in a column of the Clusters page, for
    /// sorting by it: the columns are Context (the name the cluster was
    /// given, where it has one), Cluster, Server, Namespace, Kubeconfig
    /// and Status.
    fn catalog_sort_key(&self, entry: &ClusterEntry, column: usize) -> CellValue {
        match column {
            0 => sort::text(self.settings.cluster_name(&entry.source, &entry.context).unwrap_or(&entry.context)),
            1 => sort::text(&entry.cluster),
            2 => sort::text(entry.server.as_deref().unwrap_or_default()),
            3 => sort::text(entry.namespace.as_deref().unwrap_or_default()),
            4 => sort::text(&display_path(&entry.source)),
            5 => {
                let (status, word) = connection_status(&entry.state);
                sort::status(Some((crate::sorting::level_of(status), word)))
            }
            _ => CellValue::Empty,
        }
    }

    fn catalog_row<'a>(&'a self, entry: &'a ClusterEntry, favourite: bool, widths: &[f32]) -> Element<'a, Message> {
        let t = self.theme();
        // The name the cluster was given in the app, with its context
        // after it; the context alone when it has no other name.
        let given = self.settings.cluster_name(&entry.source, &entry.context);
        let title = given.unwrap_or(&entry.context).to_string();
        let mut name = row![text(title).size(UI).font(font::UI_SEMIBOLD).wrapping(Wrapping::None)]
            .spacing(SPACE_2)
            .align_y(Alignment::Center);
        if given.is_some() {
            name = name.push(line(t, entry.context.clone(), T::TextSecondary));
        }
        if entry.is_current {
            name = name.push(widget::chip(t, "current"));
        }
        let server = match &entry.server {
            Some(server) => line(t, server.clone(), T::TextSecondary).size(MONO).font(font::MONO),
            None => line(t, "not defined", T::TextMuted),
        };
        let (status, label) = connection_status(&entry.state);
        let width = |column: usize| Length::Fixed(widths.get(column).copied().unwrap_or_default());
        let cells = row![
            cell(name, width(0)),
            cell(line(t, entry.cluster.clone(), T::TextSecondary), width(1)),
            cell(server, width(2)),
            cell(line(t, entry.namespace.clone().unwrap_or_else(|| "-".into()), T::TextSecondary), width(3)),
            cell(kubeconfig_path(t, display_path(&entry.source)), width(4)),
            cell(plancia_ui::status::status(t, status, label), width(5)),
        ]
        .spacing(SPACE_3)
        .align_y(Alignment::Center);
        // Like a row of the resource table: the fill spans the whole
        // width, with the same padding on both sides, and ends in a
        // hairline. The first slot is left empty for the star.
        let line = row![Space::new().width(ICON_BUTTON), cells].spacing(SPACE_3).align_y(Alignment::Center);
        let held = self.cluster_menu_over(&entry.context);
        let open = button(container(line).center_y(Length::Fill).padding(Padding::from([0.0, SPACE_3])))
            .width(Length::Fill)
            .height(ROW_HEIGHT + SPACE_2 - BORDER_WIDTH)
            .padding(0)
            .style(move |theme, status| {
                // While its menu is open the row keeps the fill it has
                // under the pointer.
                let status = if held { button::Status::Hovered } else { status };
                style::table_row(t, false)(theme, status)
            })
            .on_press(Message::Open(entry.context.clone()));
        // The star lies over the row, not in it: a button inside a button
        // would open the cluster as well.
        let star = chrome::star(t, star_id(&entry.context), favourite, Message::ToggleFavourite(entry.context.clone()));
        let star = container(star).padding(Padding { left: SPACE_3, ..Padding::ZERO }).center_y(Length::Fill);
        // The right button opens the cluster's menu, the one of its tile.
        let line =
            plancia_ui::menu::context_in_window(stack![open, star].height(ROW_HEIGHT + SPACE_2 - BORDER_WIDTH), |at| {
                Message::ClusterMenu(entry.context.clone(), at)
            });
        column![line, widget::divider_h(t)].into()
    }

    fn cluster_view<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let sidebar =
            container(self.sidebar(tab)).width(self.sidebar_width()).height(Length::Fill).style(style::chrome(t));
        // The dock lies under the page of whatever section shows.
        let page = self.with_dock(tab, move || match (tab.section, tab.section.planned()) {
            (section, Some(milestone)) => widget::placeholder(
                t,
                section.label(),
                format!("This section is not built yet. It arrives with milestone {milestone}."),
            ),
            (Section::Cluster, None) => self.cluster_page(tab),
            (Section::Helm, None) => self.helm_page(tab),
            (Section::ArgoCd, None) => self.argo_page(tab),
            (Section::Automations, None) => self.automations_page(tab),
            (Section::PortForwards, None) => self.forwards_page(tab),
            (Section::Access, None) => self.access_page(tab),
            (Section::TrafficPaths, None) => self.traffic_page(tab),
            (_, None) => self.browser_page(tab),
        });
        // What Argo CD was asked for is reported wherever the user went.
        let page = match self.argo_toasts(tab).filter(|_| tab.section != Section::ArgoCd) {
            Some(toasts) => iced::widget::stack![page, toasts].into(),
            None => page,
        };
        self.with_namespace_menu(tab, row![sidebar, widget::divider_v(t), page].height(Length::Fill).into())
    }

    pub(crate) fn page<'a>(&'a self, content: iced::widget::Column<'a, Message>) -> Element<'a, Message> {
        scrollable(content.spacing(SPACE_4).padding(SPACE_5).width(Length::Fill))
            .direction(plancia_ui::scroll::vertical())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::scroll(self.theme()))
            .into()
    }

    /// Title, connection badge, and the error with a retry when it failed.
    pub(crate) fn page_header<'a>(&'a self, tab: &'a ClusterTab, heading: &str) -> iced::widget::Column<'a, Message> {
        let t = self.theme();
        let (status, label) = connection_status(&tab.state);
        let title = row![widget::title(t, heading), plancia_ui::status::status(t, status, label)]
            .spacing(SPACE_3)
            .align_y(Alignment::Center);
        let mut content = column![title];
        if let ConnectionState::Failed { error } = &tab.state {
            let retry = widget::text_button(t, "Retry", Btn::Secondary, Some(Message::Reconnect(tab.id)));
            content = content.push(widget::banner(t, Banner::Error, error.clone(), Some(retry)));
        }
        content
    }

    fn cluster_page<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let entry = self.catalog.get(&tab.context);
        let or_dash = |value: Option<&String>| value.cloned().unwrap_or_else(|| "-".to_string());
        let version = tab.session.as_ref().map(|s| s.version());
        let fields = [
            Field::new("Context", tab.context.clone()),
            Field::new("Cluster", or_dash(entry.map(|e| &e.cluster))),
            Field::mono("Server", or_dash(entry.and_then(|e| e.server.as_ref()))),
            Field::new("User", or_dash(entry.and_then(|e| e.user.as_ref()))),
            Field::new("Default namespace", or_dash(entry.and_then(|e| e.namespace.as_ref()))),
            Field::new("Kubeconfig", entry.map(|e| display_path(&e.source)).unwrap_or_else(|| "-".into())),
            Field::mono("Kubernetes version", or_dash(version.map(|v| &v.git_version))),
            Field::mono("Platform", or_dash(version.map(|v| &v.platform))),
        ];
        let connection = widget::card(t, widget::heading(t, "Connection"), widget::key_value(t, fields));
        let mut page = self.page_header(tab, &tab.context);
        // How the cluster is doing comes first; how it is reached, last.
        for card in self.overview_cards(tab) {
            page = page.push(card);
        }
        self.page(page.push(connection).push(self.namespaces_card(tab)))
    }

    fn namespaces_card<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let count = match &tab.namespaces {
            Namespaces::Loaded(list) => format!("Namespaces ({})", list.len()),
            _ => "Namespaces".to_string(),
        };
        let can_refresh = tab.session.is_some() && tab.namespaces != Namespaces::Loading;
        let refresh = widget::icon_button(
            t,
            Icon::Refresh,
            "Refresh namespaces",
            can_refresh.then_some(Message::RefreshNamespaces(tab.id)),
        );
        let header =
            row![widget::heading(t, count), Space::new().width(Length::Fill), refresh].align_y(Alignment::Center);
        let body: Element<'_, Message> = match &tab.namespaces {
            Namespaces::NotLoaded => widget::muted(
                t,
                match tab.state {
                    ConnectionState::Connecting => "Waiting for the connection...",
                    _ => "Not connected.",
                },
            ),
            Namespaces::Loading => widget::muted(t, "Loading namespaces..."),
            Namespaces::Failed(error) => widget::banner(t, Banner::Error, error.clone(), None),
            Namespaces::Loaded(list) if list.is_empty() => widget::muted(t, "This cluster has no namespaces."),
            Namespaces::Loaded(list) => {
                let mut rows = column![];
                for (i, ns) in list.iter().enumerate() {
                    if i > 0 {
                        rows = rows.push(widget::divider_h(t));
                    }
                    rows = rows.push(
                        row![
                            text(ns.name.clone())
                                .size(MONO)
                                .font(font::MONO)
                                .color(t.color(T::Text))
                                .width(Length::Fill),
                            plancia_ui::status::status(t, namespace_status(ns.phase), ns.phase.label()),
                        ]
                        .height(ROW_HEIGHT)
                        .align_y(Alignment::Center),
                    );
                }
                rows.into()
            }
        };
        widget::card(t, header, body)
    }
}

fn plural(count: usize, noun: &str) -> String {
    if count == 1 { format!("1 {noun}") } else { format!("{count} {noun}s") }
}

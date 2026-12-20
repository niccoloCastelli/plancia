//! The pod honeycomb of the cluster page and of a node's side panel: the
//! pods as cells of `plancia_ui::honeycomb`, and what a cell opens.

use std::collections::BTreeSet;

use iced::widget::{Space, column, row, text};
use iced::{Alignment, Element, Length};
use plancia_core::ObjKey;
use plancia_core::status::PodCell;
use plancia_ui::honeycomb::{self, Cell, Comb};
use plancia_ui::space::*;
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, Status, widget};

use crate::app::{App, Message, TabId};
use crate::browser_view::status_of;
use crate::keys;

/// The pods a comb shows, and where the pointer and the keyboard are.
#[derive(Debug, Default)]
pub struct PodComb {
    pub comb: Comb,
    cells: Vec<PodCell>,
    pub state: honeycomb::State,
    /// How many namespaces the pods are in.
    namespaces: usize,
}

impl PodComb {
    /// Show these pods, in the order `plancia_core::status::pod_cells`
    /// gives them. The keyboard stays on the pod it was on.
    pub fn set(&mut self, cells: Vec<PodCell>) {
        if cells == self.cells {
            return;
        }
        let on = self.state.current.and_then(|index| self.comb.mark(index)).map(|mark| mark.members.start);
        let on = on.and_then(|at| self.cells.get(at)).map(|cell| cell.key.clone());
        self.namespaces = cells.iter().map(|cell| &cell.key.namespace).collect::<BTreeSet<_>>().len();
        self.comb = Comb::new(
            cells
                .iter()
                .map(|cell| Cell {
                    name: cell.key.name.clone(),
                    context: cell.key.namespace.clone().unwrap_or_default(),
                    state: match (cell.oom, cell.state.as_str()) {
                        (true, "OOMKilled") | (false, _) => cell.state.clone(),
                        (true, state) => format!("{state}, OOM-killed"),
                    },
                    status: status_of(cell.level),
                    solid: cell.oom,
                    group: format!("{} {}", cell.workload.1, cell.workload.2.name),
                })
                .collect(),
        );
        self.cells = cells;
        self.state.keep_within(self.comb.marks().len());
        if let Some(key) = on {
            let at = self.cells.iter().position(|cell| cell.key == key);
            self.state.current = at.and_then(|at| self.comb.marks().iter().position(|mark| mark.members.contains(&at)));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// How many pods, in how many namespaces: "41 in 3 namespaces".
    pub fn caption(&self) -> String {
        match (self.cells.len(), self.namespaces) {
            (0, _) => "None".to_string(),
            (pods, 1) => format!("{pods} in 1 namespace"),
            (pods, namespaces) => format!("{pods} in {namespaces} namespaces"),
        }
    }

    /// What the hexagon at `index` opens, as API group, kind and key: its
    /// pod, or the workload of its pods when it stands for several, and
    /// the first of those pods for a workload that has no list.
    pub fn target(&self, index: usize) -> Option<[(String, String, ObjKey); 2]> {
        let mark = self.comb.mark(index)?;
        let first = self.cells.get(mark.members.start)?;
        let pod = (String::new(), "Pod".to_string(), first.key.clone());
        Some(if mark.members.len() > 1 { [first.workload.clone(), pod] } else { [pod.clone(), pod] })
    }
}

/// What a state of the legend is called for pods.
fn word(status: Status) -> &'static str {
    match status {
        Status::Ok => "Running and ready",
        Status::Warning => "Need attention",
        Status::Error => "Failing",
        Status::Progress => "Pending or not ready yet",
        Status::Inactive => "Completed",
        Status::Unknown => "Unknown",
    }
}

impl App {
    /// The heading of a comb: what it shows and how many, "41 in 3
    /// namespaces".
    pub(crate) fn pod_comb_caption<'a>(&'a self, pods: &'a PodComb) -> Element<'a, Message> {
        // Small and secondary, as the other captions of the page's cards.
        text(pods.caption()).size(UI_SMALL).color(self.theme().color(T::TextSecondary)).into()
    }

    /// The comb and its legend.
    pub(crate) fn pod_comb<'a>(&'a self, id: TabId, pods: &'a PodComb) -> Element<'a, Message> {
        let t = self.theme();
        if pods.is_empty() {
            return widget::muted(t, "No pods to show.");
        }
        let focus = &self.shell.focus;
        let cells = honeycomb::honeycomb(
            t,
            &pods.comb,
            pods.state,
            focus.is_current(keys::POD_COMB),
            focus.shows_ring(keys::POD_COMB),
            move |event| Message::Comb(id, event),
        );
        let mut body = column![cells, honeycomb::legend(t, &pods.comb, word, (Icon::OomKilled, "OOM"))]
            .spacing(SPACE_2)
            .width(Length::Fill);
        if pods.comb.is_grouped() {
            body = body.push(widget::muted(t, "One cell for each workload: there are too many pods for one each."));
        }
        body.into()
    }

    /// The header of the Pods card: its name, and how many it shows.
    pub(crate) fn pod_comb_header<'a>(&'a self, pods: &'a PodComb) -> Element<'a, Message> {
        row![widget::heading(self.theme(), "Pods"), Space::new().width(Length::Fill), self.pod_comb_caption(pods)]
            .align_y(Alignment::Center)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use plancia_core::Level;

    use super::*;

    fn cell(namespace: &str, workload: &str, name: &str) -> PodCell {
        PodCell {
            key: ObjKey::new(Some(namespace), name),
            workload: ("apps".to_string(), "Deployment".to_string(), ObjKey::new(Some(namespace), workload)),
            level: Level::Ok,
            state: "Running".to_string(),
            oom: false,
        }
    }

    #[test]
    fn the_caption_counts_pods_and_namespaces() {
        let mut pods = PodComb::default();
        assert_eq!(pods.caption(), "None");
        pods.set(vec![cell("shop", "web", "web-a")]);
        assert_eq!(pods.caption(), "1 in 1 namespace");
        pods.set(vec![cell("billing", "api", "api-a"), cell("shop", "web", "web-a"), cell("shop", "web", "web-b")]);
        assert_eq!(pods.caption(), "3 in 2 namespaces");
    }

    #[test]
    fn a_cell_opens_its_pod_and_the_keyboard_stays_on_it() {
        let mut pods = PodComb::default();
        let mut killed = cell("shop", "web", "web-b");
        (killed.level, killed.state, killed.oom) = (Level::Error, "CrashLoopBackOff".to_string(), true);
        pods.set(vec![cell("shop", "web", "web-a"), killed.clone()]);
        let [first, _] = pods.target(1).unwrap();
        assert_eq!(first, (String::new(), "Pod".to_string(), ObjKey::new(Some("shop"), "web-b")));
        let mark = pods.comb.mark(1).unwrap();
        assert_eq!(
            (mark.state.as_str(), mark.solid, mark.status),
            ("CrashLoopBackOff, OOM-killed", true, Status::Error)
        );
        assert!(pods.target(2).is_none());
        // A pod joins before it: the keyboard follows the pod, not the place.
        pods.state.current = Some(1);
        pods.set(vec![cell("billing", "api", "api-a"), cell("shop", "web", "web-a"), killed]);
        assert_eq!(pods.state.current, Some(2));
        // The pod goes: the keyboard is on nothing.
        pods.set(vec![cell("billing", "api", "api-a")]);
        assert_eq!(pods.state.current, None);
    }

    #[test]
    fn a_grouped_cell_opens_its_workload() {
        let mut pods = PodComb::default();
        let many = (0..honeycomb::GROUP_ABOVE + 2)
            .map(|at| cell("shop", &format!("web-{:04}", at / 2), &format!("web-{:04}-{at:05}", at / 2)))
            .collect();
        pods.set(many);
        assert!(pods.comb.is_grouped());
        let [workload, pod] = pods.target(1).unwrap();
        assert_eq!(workload, ("apps".to_string(), "Deployment".to_string(), ObjKey::new(Some("shop"), "web-0001")));
        assert_eq!(pod.2.name, "web-0001-00002");
    }
}

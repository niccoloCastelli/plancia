//! The columns of the tables that are not the resource list: the edge of
//! a column is dragged to a width, which is kept for the table by the
//! column's title; a list that does not scroll sideways never lets its
//! columns outgrow it.

use iced::Point;
use plancia_ui::table::{ColumnWidth, Edge, Resize};

use super::*;
use crate::grid::{Event, GridId, Grids, bounded, room};

fn width(grids: &Grids, id: GridId, title: &str) -> ColumnWidth {
    grids.get(id).columns().iter().find(|column| column.title == title).expect("the column").width
}

#[test]
fn every_table_has_columns_under_its_own_name() {
    let grids = Grids::default();
    let mut keys: Vec<&str> = GridId::ALL.iter().map(|id| id.key()).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), GridId::ALL.len());
    for id in GridId::ALL {
        let columns = grids.get(id).columns();
        assert!(columns.len() >= 3, "{id:?}");
        let mut titles: Vec<&str> = columns.iter().map(|column| column.title.as_str()).collect();
        titles.sort_unstable();
        titles.dedup();
        assert_eq!(titles.len(), columns.len(), "{id:?}: a width is kept by the column's title");
    }
}

#[test]
fn a_dragged_edge_sets_the_width_of_its_column_and_it_is_kept() {
    let mut grids = Grids::default();
    let id = GridId::HelmReleases;
    assert_eq!(width(&grids, id, "Version"), ColumnWidth::Fixed(88.0));
    // A press on the handle changes nothing by itself.
    assert!(!grids.update(id, Event::Resize(3, Resize::Grab(88.0)), |_| None));
    assert_eq!(grids.get(id).resizing(), Some(3));
    // The pointer is known from its first move; the width follows it.
    assert!(!grids.update(id, Event::Resize(3, Resize::Drag(500.0)), |_| None));
    assert!(!grids.update(id, Event::Resize(3, Resize::Drag(540.0)), |_| None));
    assert_eq!(width(&grids, id, "Version"), ColumnWidth::Fixed(128.0));
    // Never narrower than a column can be.
    grids.update(id, Event::Resize(3, Resize::Drag(100.0)), |_| None);
    assert_eq!(width(&grids, id, "Version"), ColumnWidth::Fixed(plancia_ui::table::MIN_COLUMN));
    grids.update(id, Event::Resize(3, Resize::Drag(560.0)), |_| None);
    // Written once the drag is over.
    assert!(grids.update(id, Event::Resize(3, Resize::Drop), |_| None));
    assert_eq!(grids.get(id).resizing(), None);
    assert_eq!(grids.kept(id), [("Version".to_string(), 148)].into());
    // A column that shared the free room keeps the width it is given.
    grids.update(id, Event::Resize(0, Resize::Grab(300.0)), |_| None);
    grids.update(id, Event::Resize(0, Resize::Drag(10.0)), |_| None);
    grids.update(id, Event::Resize(0, Resize::Drag(-40.0)), |_| None);
    grids.update(id, Event::Resize(0, Resize::Drop), |_| None);
    assert_eq!(width(&grids, id, "Name"), ColumnWidth::Fixed(250.0));
    // The other tables are as they were, a column of the same title too.
    assert_eq!(width(&grids, GridId::ArgoApps, "Name"), ColumnWidth::Fill(5));
    assert!(grids.kept(GridId::ArgoApps).is_empty());

    // A double click fits the column to its content.
    assert!(grids.update(id, Event::Resize(5, Resize::Fit), |column| (column == 5).then_some(97.0)));
    assert_eq!(width(&grids, id, "Status"), ColumnWidth::Fixed(97.0));
    // A table that holds nothing has nothing to fit.
    assert!(!grids.update(id, Event::Resize(6, Resize::Fit), |_| None));
    assert_eq!(width(&grids, id, "Revision"), ColumnWidth::Fixed(76.0));

    // Read back from the settings file.
    let kept = [(id.key().to_string(), grids.kept(id))].into();
    let again = Grids::open(&kept);
    assert_eq!(width(&again, id, "Version"), ColumnWidth::Fixed(148.0));
    assert_eq!(width(&again, id, "Name"), ColumnWidth::Fixed(250.0));
    assert_eq!(width(&again, id, "Namespace"), ColumnWidth::Fill(3));
}

#[test]
fn a_list_that_does_not_scroll_keeps_its_columns_inside_it() {
    let mut grids = Grids::default();
    let id = GridId::Files;
    let inner = 600.0;
    // The name takes what the others leave.
    let widths = bounded(grids.get(id).columns(), inner, 0.0);
    assert_eq!(widths, [282.0, 90.0, 96.0, 132.0]);
    // The edge at the left of a column: pulled left, the column grows.
    let limit = room(grids.get(id).columns(), 3, inner, 0.0);
    assert_eq!(limit, 600.0 - 160.0 - 90.0 - 96.0);
    let send = |grids: &mut Grids, event| grids.update(id, Event::Bounded(3, Edge::Left, event, limit), |_| None);
    send(&mut grids, Resize::Grab(132.0));
    send(&mut grids, Resize::Drag(400.0));
    send(&mut grids, Resize::Drag(370.0));
    assert_eq!(width(&grids, id, "Modified"), ColumnWidth::Fixed(162.0));
    // As far as the name's least width lets it, and no further.
    send(&mut grids, Resize::Drag(-900.0));
    assert_eq!(width(&grids, id, "Modified"), ColumnWidth::Fixed(limit));
    assert!(send(&mut grids, Resize::Drop));
    let widths = bounded(grids.get(id).columns(), inner, 0.0);
    assert_eq!(widths, [160.0, 90.0, 96.0, 254.0]);

    // The window got narrower since: every column gives up its share,
    // and none goes under the narrowest a column gets.
    let narrow = bounded(grids.get(id).columns(), 380.0, 0.0);
    assert!((narrow.iter().sum::<f32>() - 380.0).abs() < 0.5, "{narrow:?}");
    assert!(narrow.iter().all(|width| *width >= plancia_ui::table::MIN_COLUMN), "{narrow:?}");
    // With a gap between the columns, that is taken off first.
    let columns = grids.get(GridId::Clusters).columns();
    let spaced = bounded(columns, 1000.0, 12.0);
    assert!((spaced.iter().sum::<f32>() - (1000.0 - 5.0 * 12.0)).abs() < 0.5, "{spaced:?}");
}

#[test]
fn the_clusters_page_keeps_the_widths_it_is_given() {
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let id = GridId::Clusters;
    shows(&app, &["CONTEXT", "SERVER", "STATUS"]);
    for event in [Resize::Grab(200.0), Resize::Drag(300.0), Resize::Drag(380.0), Resize::Drop] {
        let _ = app.update(Message::Grid(id, Event::Bounded(2, Edge::Right, event, 600.0)));
    }
    assert_eq!(width(&app.grids, id, "Server"), ColumnWidth::Fixed(280.0));
    assert_eq!(app.settings.table_widths["clusters"], [("Server".to_string(), 280)].into());
    // The page draws with it, and while an edge is held.
    let _ = app.update(Message::Grid(id, Event::Bounded(0, Edge::Right, Resize::Grab(240.0), 600.0)));
    shows(&app, &["CONTEXT", "SERVER", "STATUS"]);
    let _ = app.update(Message::Grid(id, Event::Bounded(0, Edge::Right, Resize::Drop, 600.0)));

    // A double click fits a column to the longest of what it holds.
    let _ = app.update(Message::Grid(id, Event::Bounded(1, Edge::Right, Resize::Fit, 600.0)));
    let ColumnWidth::Fixed(fitted) = width(&app.grids, id, "Cluster") else { panic!("the column is fitted") };
    let longest = app.catalog.entries().iter().map(|entry| entry.cluster.chars().count()).max().unwrap();
    assert!(fitted >= longest as f32 * 6.0 && fitted < 600.0, "{fitted} for {longest} characters");
    assert!(app.settings.table_widths["clusters"].contains_key("Cluster"));
}

fn moved_to(at: Point) -> iced::Event {
    iced::Event::Mouse(iced::mouse::Event::CursorMoved { position: at })
}

/// Drag the handle at the left of the header that says `right_of` from
/// there by `by` pixels, as a person does: press, move, let go.
fn drag_edge_before(app: &mut App, right_of: &str, by: f32) {
    use iced::mouse::{Button, Event as Mouse};
    let title = simulator(app).find(right_of).unwrap_or_else(|_| panic!("the header {right_of}")).bounds();
    // The handle is the last pixels of the column before, across the gap.
    let from = Point::new(title.x - plancia_ui::space::SPACE_3 - 4.0, title.center_y());
    drive(app, |ui| {
        ui.point_at(from);
        let _ = ui.simulate([iced::Event::Mouse(Mouse::ButtonPressed(Button::Left))]);
        Ok(())
    });
    // Held, the whole list follows the pointer, off the header too.
    drive(app, |ui| {
        for x in [from.x, from.x + by / 2.0, from.x + by] {
            let at = Point::new(x, from.y + 120.0);
            ui.point_at(at);
            let _ = ui.simulate([moved_to(at)]);
        }
        let _ = ui.simulate([iced::Event::Mouse(Mouse::ButtonReleased(Button::Left))]);
        Ok(())
    });
}

#[test]
fn the_pointer_drags_an_edge_of_the_clusters_page() {
    let mut app = app_with(&["first.yaml", "second.yaml"]);
    let id = GridId::Clusters;
    let at = |app: &App, title: &str| simulator(app).find(title).expect("the header").bounds().x;
    let (cluster, server) = (at(&app, "CLUSTER"), at(&app, "SERVER"));
    let before = server - plancia_ui::space::SPACE_3 - cluster;
    drag_edge_before(&mut app, "SERVER", 60.0);
    assert_eq!(app.grids.get(id).resizing(), None, "the drag is over");
    assert_eq!(width(&app.grids, id, "Cluster"), ColumnWidth::Fixed(before + 60.0));
    assert_eq!(app.settings.table_widths["clusters"]["Cluster"], (before + 60.0).round() as u16);
    // The header that was pressed did not sort: the handle is not it.
    assert_eq!(app.catalog_sort, None);
}

#[test]
fn the_pointer_drags_an_edge_of_the_traffic_paths() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(super::traffic::cluster()));
    let (mut app, id) = connected(&runtime, &server);
    super::traffic::shown(&runtime, &mut app, id);
    let grid = GridId::Traffic;
    assert_eq!(width(&app.grids, grid, "Status"), ColumnWidth::Fixed(272.0));
    // The edge of Status is before Host. Narrower by 100.
    drag_edge_before(&mut app, "HOST", -100.0);
    assert_eq!(width(&app.grids, grid, "Status"), ColumnWidth::Fixed(172.0));
    assert_eq!(app.grids.get(grid).resizing(), None);
    assert_eq!(app.tab(id).unwrap().traffic.as_ref().unwrap().sort, None, "a drag of the edge does not sort");
    // A double click on the same edge fits the column to what it says.
    let _ = app.update(Message::Grid(grid, Event::Resize(1, Resize::Fit)));
    let ColumnWidth::Fixed(fitted) = width(&app.grids, grid, "Status") else { panic!("the column is fitted") };
    // The lines in the list: the entry points, "1/2 backends" the longest.
    assert!((90.0..172.0).contains(&fitted), "{fitted}");
    assert_eq!(app.settings.table_widths["traffic-paths"]["Status"], fitted.round() as u16);
}

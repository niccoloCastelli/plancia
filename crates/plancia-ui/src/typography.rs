//! Type scale: font sizes in logical pixels.

/// Page titles.
pub const TITLE: f32 = 22.0;
/// Card and section headings.
pub const HEADING: f32 = 15.0;
/// Default UI text.
pub const UI: f32 = 13.0;
/// Secondary UI text, badges.
pub const UI_SMALL: f32 = 12.0;
/// Captions and section titles: semibold, sentence case, `text-secondary`
/// (`widget::label`).
pub const LABEL: f32 = 12.0;
/// Table column headers only: semibold, uppercase, `text-muted`
/// (`widget::table_header`).
pub const TABLE_HEADER: f32 = 11.0;
/// Deprecated: the eyebrow style is gone. Use [`LABEL`] for captions and
/// section titles and [`TABLE_HEADER`] for table column headers.
pub const EYEBROW: f32 = TABLE_HEADER;
/// Monospace values (versions, URLs, names).
pub const MONO: f32 = 12.0;

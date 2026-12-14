//! The glyphs and templates every gage-connect surface renders with.

/// The spinner frames, in order.
pub const SPINNER_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// The determinate progress bar template after its spinner, used by
/// the dialog theme for every bar.
pub const PROGRESS_TEMPLATE: &str =
    "{msg} [{elapsed_precise}] {bar:30.white/bright.black} ({pos}/{len})";

/// Line-style fill and remainder characters of the progress bar.
pub const PROGRESS_CHARS: &str = "▬▬";

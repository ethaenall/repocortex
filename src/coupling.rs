pub const MIN_COUNT: u32 = 2;
pub const MIN_CONFIDENCE: f64 = 0.25;
/// Commits touching more files than this are sweeping refactors / formatting
/// runs: they carry no coupling signal and would explode the pair count.
pub const MAX_FILES_PER_COMMIT: usize = 40;

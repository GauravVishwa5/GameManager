// Backward-compatible re-export shim for Game Hub v0.1.0 callers.
#[allow(unused_imports)]
pub use crate::performance::diagnostics::{
    apply_fix, build_antigravity_prompt, run_diagnostics, scan_top_ram_apps, Finding, FixAction,
    OptimizerReport, ProcessRamItem, ScoreDeduction, Severity,
};

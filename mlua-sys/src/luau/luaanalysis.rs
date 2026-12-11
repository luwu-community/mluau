//! Contains definitions from `luaanalysis.h`, Luwu's type checking and linting API.

use std::marker::{PhantomData, PhantomPinned};
use std::os::raw::{c_char, c_int};

use super::lua::lua_State;
use super::luacode::luwu_CompileOptions;

#[repr(C)]
pub struct luwu_Analysis {
    _data: [u8; 0],
    _marker: PhantomData<(*mut u8, PhantomPinned)>,
}

// Values of luwu_Diagnostic::severity (luwu_DiagnosticSeverity)
pub const LUWU_DIAGNOSTIC_ERROR: c_int = 0;
pub const LUWU_DIAGNOSTIC_WARNING: c_int = 1;
pub const LUWU_DIAGNOSTIC_NOTE: c_int = 2;

#[repr(C)]
pub struct luwu_Cancellation {
    _data: [u8; 0],
    _marker: PhantomData<(*mut u8, PhantomPinned)>,
}

// Values of luwu_ModuleOptions::config (luwu_ConfigFormat)
pub const LUWU_CONFIG_NONE: c_int = 0;
pub const LUWU_CONFIG_LUAURC: c_int = 1;
pub const LUWU_CONFIG_LUAU: c_int = 2;

#[repr(C)]
pub struct luwu_ModuleOptions {
    /// The module's compile options; only `language` matters to the checker. NULL means luwu_compile's defaults.
    pub compile: *const luwu_CompileOptions,
    /// For a config registered at `dir/.config`, its syntax (`LUWU_CONFIG_*`)
    pub config: c_int,
}

/// A fast flag an analysis checks with (luwu_AnalyzeOptions::fflags)
#[repr(C)]
pub struct luwu_FlagSetting {
    pub name: *const c_char,
    pub value: c_int,
}

#[repr(C)]
pub struct luwu_AnalyzeOptions {
    /// The longest one module's check may take, in seconds, or 0 for no limit
    pub moduletimelimit: f64,
    pub cancellation: *mut luwu_Cancellation,
    /// Boolean fast flags set on top of the default analysis flags while the analysis runs
    pub fflags: *const luwu_FlagSetting,
    pub fflagcount: usize,
    /// The preset whose flags the analysis turns on ("fixes", "recommended", "new" or "workinprogress"), or null for
    /// "recommended"
    pub fflagpreset: *const c_char,
}

#[repr(C)]
pub struct luwu_Diagnostic {
    pub module: *const c_char,
    pub kind: *const c_char,
    pub message: *const c_char,
    pub severity: c_int,
    pub beginline: c_int,
    pub begincolumn: c_int,
    pub endline: c_int,
    pub endcolumn: c_int,
}

// Values of luwu_Completion::kind (luwu_CompletionKind)
pub const LUWU_COMPLETION_PROPERTY: c_int = 0;
pub const LUWU_COMPLETION_BINDING: c_int = 1;
pub const LUWU_COMPLETION_KEYWORD: c_int = 2;
pub const LUWU_COMPLETION_STRING: c_int = 3;
pub const LUWU_COMPLETION_TYPE: c_int = 4;
pub const LUWU_COMPLETION_MODULE: c_int = 5;
pub const LUWU_COMPLETION_GENERATEDFUNCTION: c_int = 6;
pub const LUWU_COMPLETION_REQUIREPATH: c_int = 7;
pub const LUWU_COMPLETION_HOTCOMMENT: c_int = 8;

// Values of luwu_Completion::match (luwu_CompletionMatch)
pub const LUWU_COMPLETION_ANYTYPE: c_int = 0;
pub const LUWU_COMPLETION_EXPECTEDTYPE: c_int = 1;
pub const LUWU_COMPLETION_EXPECTEDCALL: c_int = 2;

#[repr(C)]
pub struct luwu_Completion {
    pub label: *const c_char,
    pub kind: c_int,
    pub r#match: c_int,
    pub deprecated: c_int,
    pub r#type: *const c_char,
    pub inserttext: *const c_char,
}

/// A require in the last analysis that found no module
#[repr(C)]
pub struct luwu_MissingModule {
    pub requirer: *const c_char,
    pub require: *const c_char,
    /// The module path the require names, or NULL when it names none (an unknown alias)
    pub path: *const c_char,
    pub line: c_int,
    pub column: c_int,
}

// No function raises into its caller: the C API catches every C++ exception and returns a status instead.
unsafe extern "C" {
    pub fn luwu_analysis_new() -> *mut luwu_Analysis;
    pub fn luwu_analysis_free(analysis: *mut luwu_Analysis);
    pub fn luwu_analysis_registerdefinitions(
        analysis: *mut luwu_Analysis,
        name: *const c_char,
        source: *const c_char,
        length: usize,
        options: *const luwu_CompileOptions,
    ) -> c_int;
    pub fn luwu_analysis_setresolver(analysis: *mut luwu_Analysis, state: *mut lua_State, r#ref: c_int);
    pub fn luwu_analysis_setrequiretop(analysis: *mut luwu_Analysis, path: *const c_char);
    pub fn luwu_analysis_registermodule(
        analysis: *mut luwu_Analysis,
        path: *const c_char,
        source: *const c_char,
        length: usize,
        options: *const luwu_ModuleOptions,
    ) -> c_int;
    pub fn luwu_analysis_modulecount(analysis: *mut luwu_Analysis) -> usize;
    pub fn luwu_analysis_getmodule(analysis: *mut luwu_Analysis, index: usize) -> *const c_char;
    pub fn luwu_analysis_analyzemodule(
        analysis: *mut luwu_Analysis,
        path: *const c_char,
        options: *const luwu_AnalyzeOptions,
    ) -> c_int;
    pub fn luwu_analysis_newcancellation() -> *mut luwu_Cancellation;
    pub fn luwu_analysis_cancel(cancellation: *mut luwu_Cancellation);
    pub fn luwu_analysis_freecancellation(cancellation: *mut luwu_Cancellation);
    pub fn luwu_analysis_extendtypes(state: *mut lua_State) -> *mut luwu_Analysis;
    pub fn luwu_analysis_diagnosticcount(analysis: *mut luwu_Analysis) -> usize;
    pub fn luwu_analysis_getdiagnostic(
        analysis: *mut luwu_Analysis,
        index: usize,
        out: *mut luwu_Diagnostic,
    ) -> c_int;
    pub fn luwu_analysis_missingmodulecount(analysis: *mut luwu_Analysis) -> usize;
    pub fn luwu_analysis_getmissingmodule(
        analysis: *mut luwu_Analysis,
        index: usize,
        out: *mut luwu_MissingModule,
    ) -> c_int;
    pub fn luwu_analysis_legend(analysis: *mut luwu_Analysis) -> *const c_char;
    pub fn luwu_analysis_lasterror(analysis: *mut luwu_Analysis) -> *const c_char;
    pub fn luwu_analysis_typeat(
        analysis: *mut luwu_Analysis,
        path: *const c_char,
        line: c_int,
        column: c_int,
    ) -> *const c_char;
    pub fn luwu_analysis_completemodule(
        analysis: *mut luwu_Analysis,
        path: *const c_char,
        line: c_int,
        column: c_int,
    ) -> c_int;
    pub fn luwu_analysis_completioncount(analysis: *mut luwu_Analysis) -> usize;
    pub fn luwu_analysis_getcompletion(
        analysis: *mut luwu_Analysis,
        index: usize,
        out: *mut luwu_Completion,
    ) -> c_int;
}

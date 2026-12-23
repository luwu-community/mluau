//! Contains definitions from `luacode.h`.

use std::marker::{PhantomData, PhantomPinned};
use std::os::raw::{c_char, c_int, c_void};
use std::{ptr, slice};

/// Luwu: the options `luwu_compile` takes (`luwu_CompileOptions` in luacode.h). The fields up to `disabledBuiltins`
/// are upstream's `lua_CompileOptions`; Luwu's come after them.
#[repr(C)]
#[non_exhaustive]
pub struct luwu_CompileOptions {
    pub optimizationLevel: c_int,
    pub debugLevel: c_int,
    pub typeInfoLevel: c_int,
    pub coverageLevel: c_int,
    pub vectorLib: *const c_char,
    pub vectorCtor: *const c_char,
    pub vectorType: *const c_char,
    pub mutableGlobals: *const *const c_char,
    pub userdataTypes: *const *const c_char,
    pub librariesWithKnownMembers: *const *const c_char,
    pub libraryMemberTypeCallback: Option<lua_LibraryMemberTypeCallback>,
    pub libraryMemberConstantCallback: Option<lua_LibraryMemberConstantCallback>,
    pub disabledBuiltins: *const *const c_char,
    pub vectorPrecision: c_int,
    /// The language the source is written in, one of the `LUA_LANGUAGE_*` constants
    pub language: c_int,
    /// Called with the work spent so far; a nonzero result stops the compile
    pub budget: Option<luwu_CompileBudgetCallback>,
    pub budgetContext: *mut c_void,
}

/// Luwu: the budget callback of `luwu_CompileOptions` (luwu_CompileBudgetCallback in luacode.h). It's `extern "C"`,
/// not `"C-unwind"`: a panic in it aborts instead of unwinding through the compiler.
pub type luwu_CompileBudgetCallback = unsafe extern "C" fn(context: *mut c_void, work: u64) -> c_int;

// Luwu: values of luwu_CompileOptions::language (lua_Language in luacode.h)
pub const LUA_LANGUAGE_LUWU: c_int = 0;
pub const LUA_LANGUAGE_LUAU: c_int = 1;
pub const LUA_LANGUAGE_LUA: c_int = 2;

impl Default for luwu_CompileOptions {
    fn default() -> Self {
        Self {
            optimizationLevel: 1,
            debugLevel: 1,
            typeInfoLevel: 0,
            coverageLevel: 0,
            vectorLib: ptr::null(),
            vectorCtor: ptr::null(),
            vectorType: ptr::null(),
            mutableGlobals: ptr::null(),
            userdataTypes: ptr::null(),
            librariesWithKnownMembers: ptr::null(),
            libraryMemberTypeCallback: None,
            libraryMemberConstantCallback: None,
            disabledBuiltins: ptr::null(),
            vectorPrecision: 0,
            // Luau, as mlua compiles it: Luwu syntax is opt-in. luwu_compile's own default is Luwu.
            language: LUA_LANGUAGE_LUAU,
            budget: None,
            budgetContext: ptr::null_mut(),
        }
    }
}

#[repr(C)]
pub struct lua_CompileConstant {
    _data: [u8; 0],
    _marker: PhantomData<(*mut u8, PhantomPinned)>,
}

/// Type table tags
#[doc(hidden)]
#[repr(i32)]
#[non_exhaustive]
pub enum luau_BytecodeType {
    Nil = 0,
    Boolean,
    Number,
    String,
    Table,
    Function,
    Thread,
    UserData,
    Vector,
    Buffer,

    Any = 15,
}

pub type lua_LibraryMemberTypeCallback =
    unsafe extern "C-unwind" fn(library: *const c_char, member: *const c_char) -> c_int;

pub type lua_LibraryMemberConstantCallback = unsafe extern "C-unwind" fn(
    library: *const c_char,
    member: *const c_char,
    constant: *mut lua_CompileConstant,
);

unsafe extern "C" {
    pub fn luau_set_compile_constant_nil(cons: *mut lua_CompileConstant);
    pub fn luau_set_compile_constant_boolean(cons: *mut lua_CompileConstant, b: c_int);
    pub fn luau_set_compile_constant_number(cons: *mut lua_CompileConstant, n: f64);
    pub fn luau_set_compile_constant_vector(cons: *mut lua_CompileConstant, x: f32, y: f32, z: f32, w: f32);
    pub fn luau_set_compile_constant_string(cons: *mut lua_CompileConstant, s: *const c_char, l: usize);
}

unsafe extern "C-unwind" {
    #[link_name = "luwu_compile"]
    pub fn luwu_compile_(
        source: *const c_char,
        size: usize,
        options: *const luwu_CompileOptions,
        outsize: *mut usize,
    ) -> *mut c_char;
}

unsafe extern "C" {
    fn free(p: *mut c_void);
}

pub unsafe fn luwu_compile(source: &[u8], options: luwu_CompileOptions) -> Vec<u8> {
    let mut outsize = 0;
    let data_ptr = luwu_compile_(
        source.as_ptr() as *const c_char,
        source.len(),
        &options,
        &mut outsize,
    );
    assert!(!data_ptr.is_null(), "luwu_compile failed");
    let data = slice::from_raw_parts(data_ptr as *mut u8, outsize).to_vec();
    free(data_ptr as *mut c_void);
    data
}

//! Contains definitions from `lualib.h`.

use std::os::raw::{c_char, c_int};

use super::lua::lua_State;

pub const LUA_COLIBNAME: *const c_char = cstr!("coroutine");
pub const LUA_TABLIBNAME: *const c_char = cstr!("table");
pub const LUA_OSLIBNAME: *const c_char = cstr!("os");
pub const LUA_STRLIBNAME: *const c_char = cstr!("string");
pub const LUA_BITLIBNAME: *const c_char = cstr!("bit32");
pub const LUA_BUFFERLIBNAME: *const c_char = cstr!("buffer");
pub const LUA_UTF8LIBNAME: *const c_char = cstr!("utf8");
pub const LUA_MATHLIBNAME: *const c_char = cstr!("math");
pub const LUA_DBLIBNAME: *const c_char = cstr!("debug");
pub const LUA_VECLIBNAME: *const c_char = cstr!("vector");
pub const LUA_INTLIBNAME: *const c_char = cstr!("integer");
#[cfg(feature = "luwu-classes")]
pub const LUA_CLASSLIBNAME: *const c_char = cstr!("class");
#[cfg(all(feature = "luwu-classes", feature = "none-primitive"))]
pub const LUA_COLLECTIONSLIBNAME: *const c_char = cstr!("collections");
#[cfg(all(feature = "luwu-classes", feature = "none-primitive"))]
pub const LUA_BUNDLELIBNAME: *const c_char = cstr!("bundle");
#[cfg(feature = "luwu-classes")]
pub const LUA_LUWONLIBNAME: *const c_char = cstr!("luwon");

unsafe extern "C-unwind" {
    pub fn luaopen_base(L: *mut lua_State) -> c_int;
    pub fn luaopen_coroutine(L: *mut lua_State) -> c_int;
    pub fn luaopen_table(L: *mut lua_State) -> c_int;
    pub fn luaopen_os(L: *mut lua_State) -> c_int;
    pub fn luaopen_string(L: *mut lua_State) -> c_int;
    pub fn luaopen_bit32(L: *mut lua_State) -> c_int;
    pub fn luaopen_buffer(L: *mut lua_State) -> c_int;
    pub fn luaopen_utf8(L: *mut lua_State) -> c_int;
    pub fn luaopen_math(L: *mut lua_State) -> c_int;
    pub fn luaopen_debug(L: *mut lua_State) -> c_int;
    pub fn luaopen_vector(L: *mut lua_State) -> c_int;
    pub fn luaopen_integer(L: *mut lua_State) -> c_int;
    #[cfg(feature = "luwu-classes")]
    pub fn luaopen_class(L: *mut lua_State) -> c_int;
    #[cfg(all(feature = "luwu-classes", feature = "none-primitive"))]
    pub fn luaopen_collections(L: *mut lua_State) -> c_int;
    // Luwu bundles: `bundle.pack`, `bundle.unpack` and `bundle.concat`, which `.(a, b)` calls
    #[cfg(all(feature = "luwu-classes", feature = "none-primitive"))]
    pub fn luaopen_bundle(L: *mut lua_State) -> c_int;
    // Luwu try expressions: the `Ok`, `Err`, `Some` and `None` globals
    #[cfg(all(feature = "luwu-classes", feature = "none-primitive"))]
    pub fn luaopen_result(L: *mut lua_State) -> c_int;
    // Luwu object notation: lives in luwu's Config library, next to the parser it reads `.luwon` text with
    #[cfg(feature = "luwu-classes")]
    pub fn luaopen_luwon(L: *mut lua_State) -> c_int;
    // Luwu serialization: in luwu's Serialization library, which sets the `serialization` global itself
    #[cfg(feature = "luwu-classes")]
    pub fn luaopen_serialization(L: *mut lua_State) -> c_int;

    // open all builtin libraries
    pub fn luaL_openlibs(L: *mut lua_State);
}
